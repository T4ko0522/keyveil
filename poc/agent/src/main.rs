use std::{env, io::Write, time::Duration};
fn main() {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match args.first().map(String::as_str) {
        Some("mock-cache") => {
            let available = match args.get(1).map(String::as_str) {
                Some("true") => true,
                Some("false") => false,
                _ => std::process::exit(2),
            };
            let force_auth = args.get(2).map(String::as_str) == Some("-k");
            let offset = if force_auth { 3 } else { 2 };
            if args[offset..] != ["-A", "--", "/mock/unused-target", "literal argument"] {
                std::process::exit(2);
            }
            // No authentication or target execution occurs in this fixture.
            if available && !force_auth {
                println!("mock-cache-used");
            } else {
                println!("mock-authentication-required");
            }
        }
        Some("descendant") => {
            std::thread::sleep(Duration::from_millis(200));
            std::fs::write(&args[1], "late side effect").unwrap();
        }
        Some("tree") => {
            let mut descendant = std::process::Command::new(env::current_exe().unwrap())
                .args(["descendant", &args[1]])
                .spawn()
                .unwrap();
            println!("tree started");
            std::io::stdout().flush().unwrap();
            descendant.wait().unwrap();
        }
        Some("echo") => {
            println!("{}", env::current_dir().unwrap().display());
            for arg in &args[1..] {
                println!("{arg:?}");
            }
            eprintln!("fixture stderr");
            std::process::exit(7);
        }
        Some("wait") => {
            println!("started");
            std::io::stdout().flush().unwrap();
            std::thread::sleep(Duration::from_secs(30));
        }
        _ => std::process::exit(2),
    }
}
