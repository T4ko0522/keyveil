#[path = "support/standalone.rs"]
mod standalone;
use std::{env, fs, path::PathBuf};

#[test]
#[ignore = "requires KEYVEIL_TEST_BIN in a disposable Linux installation without host services"]
fn native_package_refuses_without_the_system_broker() {
    let bin = PathBuf::from(env::var_os("KEYVEIL_TEST_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let home = env::temp_dir().join(format!("keyveil-install-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    for name in standalone::CLIENTS {
        assert!(bin.join(name).is_file(), "{name}");
    }
    standalone::verify(&bin, &home);
    fs::remove_dir_all(home).unwrap();
}
