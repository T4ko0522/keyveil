//! Product path fixture; executed only by the isolated guest entry point.
use super::*;

const PROGRAM: &str = "/run/current-system/sw/bin/keyveil-ssh-sudo";
const PROBE: &str = "/run/current-system/sw/bin/keyveil-vm-probe";
const ARGS: [&str; 4] = ["", "a b", "c\nd", "'quoted'"];

pub(super) fn payload(case: &str, args: &[String]) -> ExitCode {
    assert_eq!(env::current_dir().unwrap(), Path::new("/home/keyveil-ssh"));
    assert_eq!(args, ARGS);
    assert!(matches!(
        case,
        "denied" | "approved" | "exit-code" | "cancelled"
    ));
    fs::write(
        Path::new(OBSERVE).join(format!("product-{case}")),
        b"root\n",
    )
    .unwrap();
    if case == "cancelled" {
        thread::sleep(Duration::from_secs(15));
        fs::write(
            Path::new(OBSERVE).join("product-cancelled-finished"),
            b"finished",
        )
        .unwrap();
    }
    ExitCode::from(if case == "exit-code" { 7 } else { 0 })
}

pub(super) fn run() {
    for (case, allow, exit) in [
        ("denied", false, None),
        ("approved", true, Some(0)),
        ("exit-code", true, Some(7)),
        ("cancelled", true, Some(125)),
    ] {
        let mut child = Process(
            Command::new(PROGRAM)
                .args([
                    "--host",
                    "127.0.0.1",
                    "--port",
                    "2222",
                    "--login",
                    "keyveil-ssh",
                    "--user",
                    "root",
                    "--cwd",
                    "/home/keyveil-ssh",
                    "--impact",
                    "observed",
                    "--",
                    PROBE,
                    "product-payload",
                    case,
                ])
                .args(ARGS)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        click(&mut child, allow, false);
        if case == "cancelled" {
            wait_for("remote start", || {
                Path::new(OBSERVE).join("product-cancelled").exists()
            });
            assert!(
                !Path::new(OBSERVE)
                    .join("product-cancelled-finished")
                    .exists()
            );
            thread::sleep(Duration::from_secs(1));
            click(&mut child, false, true);
        }
        let result = child.wait("SSH product");
        if let Some(code) = exit {
            assert_eq!(result.code(), Some(code), "{case}");
        } else {
            assert!(!result.success(), "denied request succeeded");
        }
        let marker = Path::new(OBSERVE).join(format!("product-{case}"));
        if allow {
            assert_eq!(fs::read(marker).unwrap(), b"root\n");
        } else {
            assert!(!marker.exists());
        }
        println!("KEYVEIL_PRODUCT {case}");
        thread::sleep(Duration::from_secs(1));
    }
    let audit = fs::read_to_string("/home/fixture/.local/state/keyveil/audit.jsonl").unwrap();
    let rows: Vec<Value> = audit
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 8);
    for pair in rows.as_chunks::<2>().0 {
        assert_eq!(pair[0]["id"], pair[1]["id"]);
        assert_eq!(pair[0]["event"]["stage"], "received");
        assert_eq!(pair[1]["event"]["stage"], "finished");
        for row in pair {
            assert_eq!(row["type"], "ssh-sudo");
            for field in ["arguments", "cwd", "impact"] {
                assert!(row.get(field).is_none(), "audit exposed {field}");
            }
        }
    }
    println!("KEYVEIL_PRODUCT audit");
    println!("KEYVEIL_PRODUCT complete");
}

fn click(child: &mut Process, allow: bool, running: bool) {
    let start = Instant::now();
    let mut previous = None;
    let (x, y) = loop {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "product exited before confirmation"
        );
        assert!(start.elapsed() < LIMIT, "confirmation not displayed");
        let image = Command::new(format!("{SW}/grim"))
            .args(["-o", "HEADLESS-1", "-t", "ppm", "-"])
            .output()
            .unwrap();
        assert!(image.status.success());
        let pixels = image.stdout.splitn(4, |b| *b == b'\n').nth(3).unwrap();
        let mut found = None;
        if pixels.len() == 1280 * 720 * 3 {
            for (y, row) in pixels
                .as_chunks::<3>()
                .0
                .as_chunks::<1280>()
                .0
                .iter()
                .enumerate()
                .take(if running { 720 } else { 240 })
                .skip(if running { 0 } else { 80 })
            {
                let first = if running { 0 } else { 735 };
                let last = if running { 1280 } else { 925 };
                for (offset, &[r, g, b]) in row[first..last].iter().enumerate() {
                    if if allow {
                        g > 150 && r < 105 && b < 155
                    } else {
                        r > 200 && g < 140 && b < 145
                    } {
                        found = Some((offset + first, y));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
        }
        if let Some(position) = found
            && found == previous
        {
            break position;
        }
        previous = found;
        thread::sleep(Duration::from_millis(250));
    };
    thread::sleep(Duration::from_millis(750));
    println!("KEYVEIL_PRODUCT click allow={allow} x={x} y={y}");
    for event in [
        format!("set {x} {y}"),
        "press button1".into(),
        "release button1".into(),
    ] {
        assert!(
            Command::new(format!("{SW}/swaymsg"))
                .arg(format!("seat seat0 cursor {event}"))
                .status()
                .unwrap()
                .success()
        );
    }
}
