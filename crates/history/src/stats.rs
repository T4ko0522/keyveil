use crate::{Observation, Record};
use keyveil_core::Outcome;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Statistics {
    #[serde(rename = "type")]
    pub kind: String,
    pub result: String,
    pub count: u64,
    pub total_elapsed_ms: u128,
    pub mean_elapsed_ms: Option<f64>,
}
/// Aggregate already-filtered records, pairing received and finished events by request ID.
pub fn statistics(rows: &[Record]) -> Vec<Statistics> {
    let mut requests: BTreeMap<&str, &Record> = BTreeMap::new();
    for row in rows {
        let replace = requests.get(row.id.as_str()).is_none_or(|previous| {
            match (&previous.event, &row.event) {
                (Observation::Finished { .. }, Observation::Received) => false,
                (Observation::Received, Observation::Finished { .. }) => true,
                _ => row.timestamp >= previous.timestamp,
            }
        });
        if replace {
            requests.insert(&row.id, row);
        }
    }
    let mut groups: BTreeMap<(String, String), Statistics> = BTreeMap::new();
    for row in requests.values() {
        let (result, elapsed) = match row.event {
            Observation::Received => ("received", None),
            Observation::Finished {
                result, elapsed_ms, ..
            } => (
                match result {
                    Outcome::Success => "success",
                    Outcome::Failed => "failed",
                    Outcome::Cancelled => "cancelled",
                    Outcome::Expired => "expired",
                    Outcome::Disconnected => "disconnected",
                    Outcome::Unknown => "unknown",
                },
                Some(elapsed_ms),
            ),
        };
        let key = (row.kind.clone(), result.to_owned());
        let group = groups.entry(key.clone()).or_insert(Statistics {
            kind: key.0,
            result: key.1,
            count: 0,
            total_elapsed_ms: 0,
            mean_elapsed_ms: None,
        });
        group.count += 1;
        if let Some(elapsed) = elapsed {
            group.total_elapsed_ms += u128::from(elapsed);
            group.mean_elapsed_ms = Some(group.total_elapsed_ms as f64 / group.count as f64);
        }
    }
    groups.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Observation, Record};
    use keyveil_core::Outcome;
    fn row(id: &str, timestamp: u64, event: Observation) -> Record {
        let field = keyveil_agent::IdentityField {
            value: None,
            source: keyveil_agent::Source::Unknown,
            claim: None,
        };
        let inv = keyveil_agent::Invocation::parse(
            &[
                "--impact".into(),
                "test".into(),
                "--".into(),
                "/test".into(),
            ],
            "/".into(),
        )
        .unwrap();
        let mut row = Record::received(
            id,
            timestamp,
            &inv,
            keyveil_agent::Identity {
                harness: field.clone(),
                provider: field.clone(),
                model: field,
                model_origin: None,
            },
            false,
        );
        row.event = event;
        row
    }
    fn finished(result: Outcome, elapsed_ms: u64) -> Observation {
        Observation::Finished {
            result,
            elapsed_ms,
            exit_code: None,
            reason: None,
        }
    }
    #[test]
    fn statistics_pair_events_by_id_and_prefer_the_latest_finish() {
        let rows = vec![
            row("a", 1, Observation::Received),
            row("a", 2, finished(Outcome::Failed, 20)),
            row("a", 3, finished(Outcome::Success, 50)),
            row("b", 4, finished(Outcome::Success, 150)),
            row("a", 5, Observation::Received),
        ];
        assert_eq!(
            serde_json::to_value(statistics(&rows)).unwrap(),
            serde_json::json!([{"type":"agent-sudo","result":"success","count":2,"total_elapsed_ms":200,"mean_elapsed_ms":100.0}])
        );
    }
    #[test]
    fn statistics_keep_received_only_separate_from_unknown_results() {
        let rows = vec![
            row("a", 1, Observation::Received),
            row("a", 2, Observation::Received),
            row("b", 3, finished(Outcome::Unknown, 0)),
        ];
        assert_eq!(
            serde_json::to_value(statistics(&rows)).unwrap(),
            serde_json::json!([
            {"type":"agent-sudo","result":"received","count":1,"total_elapsed_ms":0,"mean_elapsed_ms":null},
            {"type":"agent-sudo","result":"unknown","count":1,"total_elapsed_ms":0,"mean_elapsed_ms":0.0}])
        );
        assert!(statistics(&[]).is_empty());
    }
    #[test]
    fn statistics_group_each_request_by_type_and_result() {
        let mut interaction = row("b", 1, finished(Outcome::Success, 25));
        interaction.kind = "interaction".into();
        let rows = [row("a", 1, finished(Outcome::Success, 50)), interaction];
        assert_eq!(
            serde_json::to_value(statistics(&rows)).unwrap(),
            serde_json::json!([
                {"type":"agent-sudo","result":"success","count":1,"total_elapsed_ms":50,"mean_elapsed_ms":50.0},
                {"type":"interaction","result":"success","count":1,"total_elapsed_ms":25,"mean_elapsed_ms":25.0}
            ])
        );
    }
}
