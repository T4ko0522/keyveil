use keyveil_core::Outcome;
use keyveil_history::{History, Observation, statistics};
use std::io::{self, Write};
pub fn show(history: History, args: &[String], now: u64) -> io::Result<()> {
    let mut iter = args.iter().map(String::as_str);
    let (mut kind, mut harness, mut since, mut result, mut json) = (None, None, None, None, false);
    let mut stats = false;
    let bad = || io::Error::from(io::ErrorKind::InvalidInput);
    while let Some(key) = iter.next() {
        if key == "--json" && !json {
            json = true;
            continue;
        }
        if key == "--stats" && !stats {
            stats = true;
            continue;
        }
        let value = iter.next().ok_or_else(bad)?;
        match key {
            "--type" if kind.is_none() => kind = Some(value),
            "--harness" if harness.is_none() => harness = Some(value),
            "--result" if result.is_none() => {
                result = Some(serde_json::from_value::<Outcome>(value.into()).map_err(|_| bad())?)
            }
            "--since" if since.is_none() => {
                let unit = match value.as_bytes().last() {
                    Some(b'h') => 3600,
                    Some(b'd') => 86400,
                    Some(b'm') => 60,
                    _ => return Err(bad()),
                };
                since = Some(
                    now.saturating_sub(
                        value[..value.len() - 1]
                            .parse::<u64>()
                            .ok()
                            .and_then(|n| n.checked_mul(unit))
                            .ok_or_else(bad)?,
                    ),
                );
            }
            _ => return Err(bad()),
        }
    }
    let mut rows = history.read(now)?;
    rows.retain(|row| {
        kind.is_none_or(|k| row.kind == k)
            && harness.is_none_or(|h| row.identity.harness.value.as_deref() == Some(h))
            && since.is_none_or(|t| row.timestamp >= t)
            && result
                .is_none_or(|r| matches!(row.event,Observation::Finished{result,..} if r==result))
    });
    let mut out = io::stdout().lock();
    if stats {
        let groups = statistics(&rows);
        if json {
            serde_json::to_writer(&mut out, &groups)?;
            writeln!(out)?;
        } else {
            for group in groups {
                let mean = group
                    .mean_elapsed_ms
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "?".into());
                writeln!(
                    out,
                    "{} {} count={} total_ms={} mean_ms={}",
                    group.kind, group.result, group.count, group.total_elapsed_ms, mean
                )?;
            }
        }
    } else if json {
        serde_json::to_writer(&mut out, &rows)?;
        writeln!(out)?
    } else {
        for r in rows {
            writeln!(
                out,
                "{} {:?} {:?} {:?} {:?} {:?}",
                r.timestamp,
                r.id,
                r.kind,
                r.identity.harness.value.as_deref().unwrap_or("?"),
                r.executable,
                r.event
            )?;
        }
    }
    Ok(())
}
