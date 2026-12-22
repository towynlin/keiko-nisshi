//! ADR 0001: Fly must pass TCP through on 443; TLS terminates in the app.
//! ADR 0005: Fly must not auto-stop the machine; the server exits when idle.

use toml::{Table, Value};

/// Policy violations in a `fly.toml`. Empty means it passes.
pub fn check(text: &str) -> Vec<String> {
    let cfg: Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return vec![format!("does not parse: {e}")],
    };
    let mut errors = vec![];
    if cfg.contains_key("http_service") {
        errors.push("[http_service] makes Fly's proxy terminate TLS".into());
    }
    let services: Vec<&Table> = cfg
        .get("services")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_table).collect())
        .unwrap_or_default();
    let mut has_443 = false;
    for s in &services {
        if s.get("protocol").and_then(Value::as_str) != Some("tcp") {
            errors.push("every [[services]] must use protocol \"tcp\"".into());
        }
        if s.get("auto_stop_machines").and_then(Value::as_str) != Some("off") {
            errors.push("auto_stop_machines must be \"off\": it would drop pending pushes".into());
        }
        for p in s
            .get("ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let port = p.get("port").and_then(Value::as_integer);
            has_443 |= port == Some(443);
            if p.get("handlers")
                .and_then(Value::as_array)
                .is_some_and(|h| !h.is_empty())
            {
                errors.push(format!("port {port:?}: handlers must be empty or absent"));
            }
        }
    }
    if !has_443 {
        errors.push("no service exposes port 443".into());
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::check;

    const OK: &str = "[[services]]\nprotocol = \"tcp\"\ninternal_port = 8443\nauto_stop_machines = \"off\"\n[[services.ports]]\nport = 443\n";

    #[test]
    fn passthrough_passes() {
        assert!(check(OK).is_empty());
        assert!(check(&format!("{OK}handlers = []\n")).is_empty());
    }

    #[test]
    fn tls_termination_fails() {
        assert_eq!(
            check(&format!("{OK}handlers = [\"tls\", \"http\"]\n")).len(),
            1
        );
        assert!(!check("[http_service]\ninternal_port = 8443\n").is_empty());
        assert!(!check(&OK.replace("\"tcp\"", "\"udp\"")).is_empty());
        assert!(!check(&OK.replace("443", "8443")).is_empty());
    }

    #[test]
    fn auto_stop_fails() {
        assert_eq!(check(&OK.replace("\"off\"", "\"stop\"")).len(), 1);
    }
}
