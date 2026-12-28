#![cfg(windows)]

use pc_guard_core::ports::PowerEventSource;
use pc_guard_power::{PowerEventReader, WindowsEventLog};

#[test]
fn reads_real_system_log_and_second_poll_is_empty() {
    let reader = PowerEventReader::new(Box::new(WindowsEventLog::system()));

    let first_poll = reader.poll_power_events().expect("consulta real ao canal System");
    for event in &first_poll {
        assert!(matches!(event.event_id, 41 | 6008));
        assert!(event.record_id > 0);
    }
    let highest = first_poll
        .iter()
        .map(|event| event.record_id)
        .max()
        .unwrap_or(0);
    assert_eq!(reader.last_processed(), highest);

    let second_poll = reader
        .poll_power_events()
        .expect("segunda consulta real ao canal System");
    assert!(
        second_poll.is_empty(),
        "eventos já processados não podem voltar no poll seguinte: {second_poll:?}"
    );
    assert_eq!(reader.last_processed(), highest);
}
