use std::sync::Mutex;

use pc_guard_core::ports::{PowerEvent, PowerEventSource};

use crate::parser::{parse_events_tolerant, POWER_EVENT_IDS};

pub trait RawEventLog: Send + Sync {
    fn query_xml(&self) -> anyhow::Result<Vec<String>>;
}

pub struct PowerEventReader {
    log: Box<dyn RawEventLog>,
    event_ids: Vec<u32>,
    last_processed: Mutex<u64>,
}

impl PowerEventReader {
    pub fn new(log: Box<dyn RawEventLog>) -> Self {
        Self::from_last_processed(log, 0)
    }

    pub fn from_last_processed(log: Box<dyn RawEventLog>, last_processed: u64) -> Self {
        Self {
            log,
            event_ids: POWER_EVENT_IDS.to_vec(),
            last_processed: Mutex::new(last_processed),
        }
    }

    pub fn with_event_ids(mut self, event_ids: Vec<u32>) -> Self {
        self.event_ids = event_ids;
        self
    }

    pub fn last_processed(&self) -> u64 {
        *self
            .last_processed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Marca um registro (e todos os anteriores) como já tratados.
    /// Só avança o cursor; nunca regride.
    pub fn acknowledge(&self, record_id: u64) {
        let mut last = self
            .last_processed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if record_id > *last {
            *last = record_id;
        }
    }
}

impl PowerEventSource for PowerEventReader {
    fn poll_power_events(&self) -> anyhow::Result<Vec<PowerEvent>> {
        let documents = self.log.query_xml()?;

        let mut parsed = Vec::new();
        for document in &documents {
            let (events, failures) = parse_events_tolerant(document, &self.event_ids);
            for failure in failures {
                tracing::warn!(
                    %failure,
                    "registro do log de eventos ignorado por falha de parse"
                );
            }
            parsed.extend(events);
        }
        parsed.sort_by_key(|event| event.record_id);

        let mut last = self
            .last_processed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(highest_parsed) = parsed.last().map(|event| event.record_id) {
            if highest_parsed < *last {
                tracing::warn!(
                    last_processed = *last,
                    highest_parsed,
                    "numeração do canal reiniciada; cursor será zerado para entregar os eventos novos"
                );
                *last = 0;
            }
        }

        // Cursor local para filtrar e desempatar duplicatas do lote sem avançar o estado
        // antes do acknowledge do consumidor.
        let mut cursor = *last;
        let mut fresh = Vec::new();
        for event in parsed {
            if event.record_id > cursor {
                cursor = event.record_id;
                fresh.push(event);
            }
        }

        Ok(fresh)
    }
}
