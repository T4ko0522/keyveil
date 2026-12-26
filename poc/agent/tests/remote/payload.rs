use std::{fs::OpenOptions, io::Write, path::PathBuf, time::Duration};
fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let marker = PathBuf::from(arguments.next().unwrap());
    let mode = arguments.next().unwrap();
    if let Some(cwd) = arguments.next() {
        let expected = PathBuf::from(cwd);
        std::env::set_current_dir(&expected).unwrap();
        assert_eq!(std::env::current_dir().unwrap(), expected);
        std::fs::write(
            marker.with_extension("cwd"),
            std::env::current_dir().unwrap().to_str().unwrap(),
        )
        .unwrap();
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(marker)
        .unwrap();
    file.write_all(b"started\n").unwrap();
    file.sync_all().unwrap();
    if mode == "wait" {
        std::thread::sleep(Duration::from_secs(2));
    }
    file.write_all(b"finished\n").unwrap();
    file.sync_all().unwrap();
}
