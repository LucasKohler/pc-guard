#![cfg(windows)]

use pc_guard_core::ports::PowerEventSource;
use pc_guard_power::{PowerEventReader, WindowsEventLog};

#[test]
fn reads_real_system_log_and_dedupes_after_acknowledge() {
    let reader = PowerEventReader::new(Box::new(WindowsEventLog::system()));

    let first_poll = reader
        .poll_power_events()
        .expect("consulta real ao canal System");
    for event in &first_poll {
        assert!(matches!(event.event_id, 41 | 6008));
        assert!(event.record_id > 0);
    }
    assert_eq!(
        reader.last_processed(),
        0,
        "poll não pode avançar o cursor sem acknowledge"
    );

    let redelivered = reader
        .poll_power_events()
        .expect("segunda consulta real ao canal System");
    for event in &first_poll {
        assert!(
            redelivered
                .iter()
                .any(|again| again.record_id == event.record_id && again.event_id == event.event_id),
            "sem acknowledge o evento {} (record {}) deve ser reentregue",
            event.event_id,
            event.record_id
        );
    }
    assert_eq!(reader.last_processed(), 0);

    let highest = first_poll
        .iter()
        .chain(redelivered.iter())
        .map(|event| event.record_id)
        .max()
        .unwrap_or(0);
    reader.acknowledge(highest);
    assert_eq!(reader.last_processed(), highest);

    let after_ack = reader
        .poll_power_events()
        .expect("consulta real após acknowledge");
    assert!(
        after_ack.is_empty(),
        "eventos já confirmados não podem voltar: {after_ack:?}"
    );
}
