use std::collections::HashMap;
use zbus::zvariant::OwnedValue;

pub fn users(identities: Vec<(String, HashMap<String, OwnedValue>)>) -> Vec<u32> {
    let mut users = Vec::new();
    for (kind, fields) in identities {
        if kind == "unix-user"
            && let Some(value) = fields.get("uid")
            && let Ok(uid) = u32::try_from(value)
            && !users.contains(&uid)
        {
            users.push(uid);
        }
    }
    users
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_authority_supplied_unix_users() {
        let identities = vec![
            (
                "unix-user".into(),
                HashMap::from([("uid".into(), OwnedValue::from(42u32))]),
            ),
            (
                "unix-user".into(),
                HashMap::from([("uid".into(), OwnedValue::from(42u32))]),
            ),
            (
                "unix-group".into(),
                HashMap::from([("uid".into(), OwnedValue::from(7u32))]),
            ),
            ("unix-user".into(), HashMap::new()),
        ];
        assert_eq!(users(identities), vec![42]);
    }
}
