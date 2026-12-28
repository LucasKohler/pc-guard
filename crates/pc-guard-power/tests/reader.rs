use std::collections::VecDeque;
use std::sync::Mutex;

use pc_guard_core::ports::PowerEventSource;
use pc_guard_power::{PowerEventReader, RawEventLog};

/// Fake do log de eventos do Windows: o serviço externo não pode ser controlado no teste.
struct FakeEventLog {
    responses: Mutex<VecDeque<anyhow::Result<Vec<String>>>>,
}

impl FakeEventLog {
    fn responding_with(responses: Vec<anyhow::Result<Vec<String>>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
        }
    }
}

impl RawEventLog for FakeEventLog {
    fn query_xml(&self) -> anyhow::Result<Vec<String>> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(Vec::new()))
    }
}

fn docs(docs: &[&str]) -> anyhow::Result<Vec<String>> {
    Ok(docs.iter().map(|doc| doc.to_string()).collect())
}

#[test]
fn normal_boot_reports_no_new_power_events() {
    let reader = PowerEventReader::new(Box::new(FakeEventLog::responding_with(vec![
        docs(&[include_str!("fixtures/normal_boot.xml")]),
        docs(&[include_str!("fixtures/normal_boot.xml")]),
    ])));

    assert!(reader.poll_power_events().unwrap().is_empty());
    assert_eq!(reader.last_processed(), 0);

    assert!(reader.poll_power_events().unwrap().is_empty());
    assert_eq!(reader.last_processed(), 0);
}

#[test]
fn first_poll_returns_all_power_events_ordered_by_record_id() {
    let reader = PowerEventReader::new(Box::new(FakeEventLog::responding_with(vec![docs(&[
        include_str!("fixtures/event6008_eventlog.xml"),
        include_str!("fixtures/event41_kernel_power.xml"),
    ])])));

    let events = reader.poll_power_events().unwrap();

    let found: Vec<(u32, u64)> = events
        .iter()
        .map(|event| (event.event_id, event.record_id))
        .collect();
    assert_eq!(found, vec![(41, 182345), (6008, 182346)]);
    assert_eq!(reader.last_processed(), 182346);
}

#[test]
fn deduplicates_records_at_or_below_last_processed() {
    let reader = PowerEventReader::from_last_processed(
        Box::new(FakeEventLog::responding_with(vec![
            docs(&[include_str!("fixtures/mixed_power_stream.xml")]),
            docs(&[include_str!("fixtures/mixed_power_stream.xml")]),
        ])),
        182340,
    );

    let events = reader.poll_power_events().unwrap();

    let found: Vec<(u32, u64)> = events
        .iter()
        .map(|event| (event.event_id, event.record_id))
        .collect();
    assert_eq!(
        found,
        vec![(6008, 182341), (41, 182343)],
        "record 182340 (<= last_processed) deveria ser descartado"
    );
    assert_eq!(reader.last_processed(), 182343);

    assert!(
        reader.poll_power_events().unwrap().is_empty(),
        "segundo poll com os mesmos registros não deve repetir eventos já processados"
    );
    assert_eq!(reader.last_processed(), 182343);
}

#[test]
fn record_equal_to_last_processed_is_skipped_and_later_records_advance_state() {
    let reader = PowerEventReader::from_last_processed(
        Box::new(FakeEventLog::responding_with(vec![
            docs(&[
                include_str!("fixtures/event41_kernel_power.xml"),
                include_str!("fixtures/event6008_eventlog.xml"),
            ]),
            docs(&[
                include_str!("fixtures/event6008_eventlog.xml"),
                include_str!("fixtures/event41_kernel_power.xml"),
            ]),
        ])),
        182345,
    );

    let events = reader.poll_power_events().unwrap();

    assert_eq!(
        events
            .iter()
            .map(|event| event.record_id)
            .collect::<Vec<_>>(),
        vec![182346],
        "record 182345 é igual a last_processed e deve ser ignorado; 182346 é novo"
    );
    assert_eq!(reader.last_processed(), 182346);
    assert!(reader.poll_power_events().unwrap().is_empty());
}

#[test]
fn records_below_last_processed_do_not_regress_state() {
    let reader = PowerEventReader::from_last_processed(
        Box::new(FakeEventLog::responding_with(vec![docs(&[
            include_str!("fixtures/event41_kernel_power.xml"),
        ])])),
        182400,
    );

    assert!(reader.poll_power_events().unwrap().is_empty());
    assert_eq!(reader.last_processed(), 182400);
}

#[test]
fn error_from_event_log_propagates_without_advancing_last_processed() {
    let reader = PowerEventReader::new(Box::new(FakeEventLog::responding_with(vec![
        Err(anyhow::anyhow!("acesso negado ao canal System")),
        docs(&[include_str!("fixtures/event41_kernel_power.xml")]),
    ])));

    let error = reader.poll_power_events().unwrap_err();
    assert!(error.to_string().contains("acesso negado ao canal System"));
    assert_eq!(reader.last_processed(), 0);

    let events = reader.poll_power_events().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].record_id, 182345);
    assert_eq!(reader.last_processed(), 182345);
}

#[test]
fn reader_is_usable_as_dyn_power_event_source() {
    let source: Box<dyn PowerEventSource> = Box::new(PowerEventReader::new(Box::new(
        FakeEventLog::responding_with(vec![docs(&[include_str!("fixtures/mixed_power_stream.xml")])]),
    )));

    let events = source.poll_power_events().unwrap();

    assert_eq!(
        events
            .iter()
            .map(|event| event.record_id)
            .collect::<Vec<_>>(),
        vec![182340, 182341, 182343]
    );
}
