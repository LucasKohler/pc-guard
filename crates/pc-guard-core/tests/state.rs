use std::fs;

use chrono::{TimeZone, Utc};
use pc_guard_core::state::{ProfileSnapshot, State, StateStore};
use serde_json::json;
use tempfile::tempdir;

fn full_state() -> State {
    State {
        last_power_record_id: Some(42),
        active_profile: Some("jogo".to_string()),
        previous_snapshot: Some(ProfileSnapshot {
            profile: "trabalho".to_string(),
            captured_at: Utc.with_ymd_and_hms(2025, 1, 2, 3, 4, 5).unwrap(),
            details: json!({ "refresh_hz": 120, "power_plan": "Equilibrado" }),
        }),
        ..State::default()
    }
}

#[test]
fn save_and_load_roundtrip_state_json() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    let store = StateStore::new(&path);
    let state = full_state();

    store.save(&state).expect("salvar estado");
    let loaded = store.load().expect("carregar estado");

    assert_eq!(loaded, state);
    let raw = fs::read_to_string(&path).expect("state.json deve existir");
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["last_power_record_id"], 42);
    assert_eq!(value["active_profile"], "jogo");
    assert_eq!(value["previous_snapshot"]["profile"], "trabalho");

    let entries: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries,
        vec!["state.json".to_string()],
        "não deve sobrar temporário"
    );
}

#[test]
fn missing_state_file_loads_default() {
    let dir = tempdir().unwrap();
    let store = StateStore::new(dir.path().join("state.json"));
    assert_eq!(store.load().unwrap(), State::default());
}

#[test]
fn atomic_save_replaces_existing_state_and_creates_parent_dirs() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("nested").join("state.json");
    let store = StateStore::new(&path);

    let first = State {
        last_power_record_id: Some(1),
        active_profile: Some("trabalho".to_string()),
        previous_snapshot: None,
        ..State::default()
    };
    store.save(&first).unwrap();

    let second = State {
        last_power_record_id: Some(2),
        active_profile: Some("parsec".to_string()),
        previous_snapshot: None,
        ..State::default()
    };
    store.save(&second).unwrap();

    assert_eq!(store.load().unwrap(), second);
    let entries: Vec<String> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["state.json".to_string()]);
}

#[test]
fn corrupt_state_file_returns_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    fs::write(&path, "{ isto não é json").unwrap();
    let store = StateStore::new(&path);
    assert!(store.load().is_err());
}

#[test]
fn deduplicates_power_records_by_id_and_persists() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    let store = StateStore::new(&path);
    let mut state = State::default();

    assert!(store.mark_power_record_processed(&mut state, 41).unwrap());
    assert_eq!(state.last_power_record_id, Some(41));
    assert_eq!(store.load().unwrap().last_power_record_id, Some(41));

    assert!(!store.mark_power_record_processed(&mut state, 41).unwrap());
    assert!(!store.mark_power_record_processed(&mut state, 40).unwrap());
    assert_eq!(state.last_power_record_id, Some(41));

    assert!(StateStore::is_power_record_duplicate(&state, 41));
    assert!(!StateStore::is_power_record_duplicate(&state, 42));

    assert!(store.mark_power_record_processed(&mut state, 42).unwrap());
    assert_eq!(state.last_power_record_id, Some(42));
    assert_eq!(store.load().unwrap().last_power_record_id, Some(42));
}
