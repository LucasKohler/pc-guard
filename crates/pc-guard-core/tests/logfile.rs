use pc_guard_core::logfile::RotatingLog;

#[test]
fn rotating_log_moves_current_file_aside_when_it_grows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pc-guard.log");
    let log = RotatingLog::new(&path, 32);
    log.append("primeira linha de log bem longa").unwrap();
    log.append("segunda linha que deve rotacionar o arquivo")
        .unwrap();

    assert!(path.exists(), "log atual deve existir após a rotação");
    let backup = dir.path().join("pc-guard.log.1");
    assert!(backup.exists(), "rotação deve criar pc-guard.log.1");
    let current = std::fs::read_to_string(&path).unwrap();
    assert!(
        current.contains("segunda linha"),
        "arquivo atual deve ter a linha nova: {current}"
    );
}
