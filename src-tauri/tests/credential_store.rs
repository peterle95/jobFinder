#[test]
#[ignore = "Uses a disposable credential in the actual OS secret store"]
fn native_credential_roundtrip() {
    let account = format!(
        "jobfinder-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let entry = keyring::Entry::new("local.jobfinder.credential-test", &account).unwrap();
    entry.set_password("disposable-secret").unwrap();
    let loaded = entry.get_password();
    entry.delete_credential().unwrap();
    assert_eq!(loaded.unwrap(), "disposable-secret");
    assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
}
