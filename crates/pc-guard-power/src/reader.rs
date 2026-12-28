use std::sync::Mutex;

use pc_guard_core::ports::{PowerEvent, PowerEventSource};

use crate::parser::{parse_events, POWER_EVENT_IDS};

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
}

impl PowerEventSource for PowerEventReader {
    fn poll_power_events(&self) -> anyhow::Result<Vec<PowerEvent>> {
        let documents = self.log.query_xml()?;

        let mut parsed = Vec::new();
        for document in &documents {
            parsed.extend(parse_events(document, &self.event_ids)?);
        }
        parsed.sort_by_key(|event| event.record_id);

        let mut last = self
            .last_processed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut highest = *last;
        let mut fresh = Vec::new();
        for event in parsed {
            if event.record_id > highest {
                highest = event.record_id;
                fresh.push(event);
            }
        }
        *last = highest;

        Ok(fresh)
    }
}
