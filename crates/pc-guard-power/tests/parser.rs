use chrono::{DateTime, Utc};
use pc_guard_power::{parse_power_events, ParseError};

fn ts(value: &str) -> DateTime<Utc> {
    value.parse::<DateTime<Utc>>().unwrap()
}

#[test]
fn extracts_event_41_kernel_power_from_windows_xml() {
    let events = parse_power_events(include_str!("fixtures/event41_kernel_power.xml")).unwrap();

    assert_eq!(events.len(), 1, "esperava um único evento 41: {events:?}");
    let event = &events[0];
    assert_eq!(event.event_id, 41);
    assert_eq!(event.record_id, 182345);
    assert_eq!(event.timestamp, ts("2024-08-25T18:30:12.3456789Z"));
    assert!(
        event
            .message
            .contains("reiniciado sem passar antes pelo desligamento normal"),
        "mensagem renderizada do evento 41 ausente: {:?}",
        event.message
    );
}

#[test]
fn extracts_event_6008_eventlog_from_windows_xml() {
    let events = parse_power_events(include_str!("fixtures/event6008_eventlog.xml")).unwrap();

    assert_eq!(events.len(), 1, "esperava um único evento 6008: {events:?}");
    let event = &events[0];
    assert_eq!(event.event_id, 6008);
    assert_eq!(event.record_id, 182346);
    assert_eq!(event.timestamp, ts("2024-08-25T18:30:25Z"));
    assert!(
        event
            .message
            .contains("encerramento anterior do sistema às 18:28:11 do dia 25/08/2024"),
        "mensagem renderizada do evento 6008 ausente: {:?}",
        event.message
    );
}

#[test]
fn filters_out_irrelevant_system_events() {
    let events = parse_power_events(include_str!("fixtures/irrelevant_events.xml")).unwrap();

    assert!(
        events.is_empty(),
        "eventos irrelevantes (6005/6006/7036/1074) não deveriam virar eventos de energia: {events:?}"
    );
}

#[test]
fn keeps_only_power_events_from_mixed_stream() {
    let events = parse_power_events(include_str!("fixtures/mixed_power_stream.xml")).unwrap();

    let found: Vec<(u32, u64)> = events
        .iter()
        .map(|event| (event.event_id, event.record_id))
        .collect();
    assert_eq!(
        found,
        vec![(41, 182340), (6008, 182341), (41, 182343)],
        "o stream misto deveria render só os eventos 41 e 6008, na ordem do documento"
    );
}

#[test]
fn normal_boot_fixture_yields_no_power_events() {
    let events = parse_power_events(include_str!("fixtures/normal_boot.xml")).unwrap();

    assert!(
        events.is_empty(),
        "boot normal (6005/12/7036) não deveria produzir eventos de energia: {events:?}"
    );
}

#[test]
fn composes_message_from_event_data_when_rendering_info_is_absent() {
    let xml = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Microsoft-Windows-Kernel-Power'/><EventID>41</EventID><TimeCreated SystemTime='2024-08-25T18:30:12.3456789Z'/><EventRecordID>900</EventRecordID><Channel>System</Channel></System><EventData><Data Name='BugcheckCode'>0</Data><Data Name='PowerButtonTimestamp'>1315&amp;0</Data><Data Name='Nota'>caiu &lt;repentinamente&gt; &quot;fora&quot; do ar &apos;sem aviso&apos;</Data></EventData></Event>";

    let events = parse_power_events(xml).unwrap();

    assert_eq!(events.len(), 1);
    let message = &events[0].message;
    assert!(message.contains("BugcheckCode=0"), "mensagem: {message:?}");
    assert!(
        message.contains("PowerButtonTimestamp=1315&0"),
        "entidades XML deveriam ser decodificadas: {message:?}"
    );
    assert!(
        message.contains("caiu <repentinamente> \"fora\" do ar 'sem aviso'"),
        "entidades XML deveriam ser decodificadas: {message:?}"
    );
}

#[test]
fn ignores_non_power_event_ids_even_when_they_look_like_crashes() {
    let xml = "<Event><System><EventID>1000</EventID><TimeCreated SystemTime='2024-08-25T18:30:12.0000000Z'/><EventRecordID>77</EventRecordID></System><EventData><Data Name='param1'>app.exe</Data></EventData><RenderingInfo><Message>Falha do aplicativo</Message></RenderingInfo></Event>";

    let events = parse_power_events(xml).unwrap();

    assert!(events.is_empty(), "evento 1000 não é 41/6008: {events:?}");
}

#[test]
fn rejects_garbage_that_is_not_xml() {
    let error = parse_power_events("isto não é xml").unwrap_err();

    assert!(matches!(error, ParseError::InvalidXml(_)), "erro: {error:?}");
}

#[test]
fn accepts_double_quoted_attributes_and_xml_declaration() {
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Event xmlns=\"http://schemas.microsoft.com/win/2004/08/events/event\"><System><EventID Qualifiers=\"16384\">6008</EventID><TimeCreated SystemTime=\"2024-08-25T18:30:25.0000000Z\"/><EventRecordID>555</EventRecordID></System><EventData><Data>18:28:11</Data><Data></Data></EventData></Event>";

    let events = parse_power_events(xml).unwrap();

    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_id, 6008);
    assert_eq!(events[0].record_id, 555);
    assert!(events[0].message.contains("18:28:11"));
}
