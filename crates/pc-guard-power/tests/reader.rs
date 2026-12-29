use std::collections::VecDeque;
use std::sync::Mutex;

use pc_guard_core::ports::{PowerEvent, PowerEventSource};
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

fn records(events: &[PowerEvent]) -> Vec<u64> {
    events.iter().map(|event| event.record_id).collect()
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
    assert_eq!(
        reader.last_processed(),
        0,
        "poll não pode avançar o cursor sem acknowledge"
    );
    reader.acknowledge(182346);
    assert_eq!(reader.last_processed(), 182346);
}

#[test]
fn poll_redelivers_events_until_acknowledge_and_dedupes_after() {
    let reader = PowerEventReader::new(Box::new(FakeEventLog::responding_with(vec![
        docs(&[include_str!("fixtures/mixed_power_stream.xml")]),
        docs(&[include_str!("fixtures/mixed_power_stream.xml")]),
        docs(&[include_str!("fixtures/mixed_power_stream.xml")]),
    ])));

    let first = reader.poll_power_events().unwrap();
    assert_eq!(records(&first), vec![182340, 182341, 182343]);
    assert_eq!(reader.last_processed(), 0);

    let second = reader.poll_power_events().unwrap();
    assert_eq!(
        records(&second),
        vec![182340, 182341, 182343],
        "sem acknowledge o poll seguinte deve reentregar os mesmos eventos"
    );
    assert_eq!(reader.last_processed(), 0);

    reader.acknowledge(182343);
    let third = reader.poll_power_events().unwrap();
    assert!(
        third.is_empty(),
        "após acknowledge os eventos confirmados não podem voltar: {third:?}"
    );
    assert_eq!(reader.last_processed(), 182343);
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
    assert_eq!(reader.last_processed(), 182340);

    reader.acknowledge(182343);
    assert!(
        reader.poll_power_events().unwrap().is_empty(),
        "após acknowledge os registros já processados não devem repetir"
    );
    assert_eq!(reader.last_processed(), 182343);
}

#[test]
fn record_equal_to_last_processed_is_skipped_until_acknowledge_advances() {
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
        records(&events),
        vec![182346],
        "record 182345 é igual a last_processed e deve ser ignorado; 182346 é novo"
    );
    assert_eq!(reader.last_processed(), 182345);

    reader.acknowledge(182346);
    assert_eq!(reader.last_processed(), 182346);
    assert!(reader.poll_power_events().unwrap().is_empty());
}

#[test]
fn acknowledge_never_regresses_cursor() {
    let reader = PowerEventReader::from_last_processed(
        Box::new(FakeEventLog::responding_with(vec![])),
        182400,
    );

    reader.acknowledge(182345);
    assert_eq!(reader.last_processed(), 182400);
    reader.acknowledge(182400);
    assert_eq!(reader.last_processed(), 182400);
    reader.acknowledge(182401);
    assert_eq!(reader.last_processed(), 182401);
}

#[test]
fn detects_log_reset_and_delivers_new_events() {
    let reader = PowerEventReader::from_last_processed(
        Box::new(FakeEventLog::responding_with(vec![
            docs(&[include_str!("fixtures/channel_reset_events.xml")]),
            docs(&[include_str!("fixtures/channel_reset_events.xml")]),
            docs(&[include_str!("fixtures/channel_reset_events.xml")]),
        ])),
        182400,
    );

    let events = reader.poll_power_events().unwrap();
    assert_eq!(
        records(&events),
        vec![5, 6],
        "com a numeração reiniciada, os eventos novos (records 5 e 6) devem ser entregues"
    );
    assert_eq!(
        reader.last_processed(),
        0,
        "o cursor precisa voltar a zero para permitir acknowledge da nova numeração"
    );

    let redelivered = reader.poll_power_events().unwrap();
    assert_eq!(records(&redelivered), vec![5, 6]);

    reader.acknowledge(6);
    assert_eq!(reader.last_processed(), 6);
    assert!(reader.poll_power_events().unwrap().is_empty());
}

#[test]
fn reset_delivery_honors_partial_acknowledge() {
    let reader = PowerEventReader::from_last_processed(
        Box::new(FakeEventLog::responding_with(vec![
            docs(&[include_str!("fixtures/channel_reset_events.xml")]),
            docs(&[include_str!("fixtures/channel_reset_events.xml")]),
        ])),
        182400,
    );

    let first = reader.poll_power_events().unwrap();
    assert_eq!(records(&first), vec![5, 6]);

    reader.acknowledge(5);
    let second = reader.poll_power_events().unwrap();
    assert_eq!(
        records(&second),
        vec![6],
        "após acknowledge parcial (5), só o record 6 deve ser reentregue"
    );
}

#[test]
fn skips_corrupt_records_and_keeps_newer_valid_events() {
    let reader = PowerEventReader::new(Box::new(FakeEventLog::responding_with(vec![
        docs(&[include_str!("fixtures/corrupt_record_stream.xml")]),
        docs(&[include_str!("fixtures/corrupt_record_stream.xml")]),
    ])));

    let events = reader.poll_power_events().unwrap();
    assert_eq!(
        records(&events),
        vec![182500, 182502],
        "o registro 182501 corrompido não pode abortar os registros válidos mais novos"
    );
    assert_eq!(reader.last_processed(), 0);

    reader.acknowledge(182502);
    assert!(reader.poll_power_events().unwrap().is_empty());
}

#[test]
fn skips_unparseable_document_and_keeps_other_documents() {
    let reader = PowerEventReader::new(Box::new(FakeEventLog::responding_with(vec![docs(&[
        "<Event><System><EventID>41",
        include_str!("fixtures/event41_kernel_power.xml"),
    ])])));

    let events = reader.poll_power_events().unwrap();
    assert_eq!(records(&events), vec![182345]);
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
    assert_eq!(reader.last_processed(), 0);
    reader.acknowledge(182345);
    assert_eq!(reader.last_processed(), 182345);
}

#[test]
fn reader_is_usable_as_dyn_power_event_source() {
    let source: Box<dyn PowerEventSource> = Box::new(PowerEventReader::new(Box::new(
        FakeEventLog::responding_with(vec![docs(&[include_str!(
            "fixtures/mixed_power_stream.xml"
        )])]),
    )));

    let events = source.poll_power_events().unwrap();

    assert_eq!(records(&events), vec![182340, 182341, 182343]);
}
