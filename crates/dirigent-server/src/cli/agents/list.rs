//! `dirigent agents list`.

use serde_json::json;

use super::{AgentsEnv, Terminal, method_name, pinned_version, table};

/// Prints every entry: id, name, trust, install methods and the installed version.
pub(super) fn list(env: &AgentsEnv, as_json: bool, term: &mut Terminal<'_>) -> anyhow::Result<()> {
    let mut rows =
        vec![["ID", "NAME", "TRUST", "METHODS", "PINNED", "INSTALLED"].map(str::to_owned).to_vec()];
    let mut values = Vec::new();
    for (spec, _) in &env.entries {
        let mut methods: Vec<&str> = spec.install.iter().map(method_name).collect();
        if spec.system.is_some() {
            methods.push("system");
        }
        let installed = env.installer.installed(&spec.id).map(|r| r.version);
        let pinned = pinned_version(spec);
        let trust = serde_json::to_value(spec.trust)?.as_str().unwrap_or_default().to_owned();
        rows.push(vec![
            spec.id.to_string(),
            spec.name.clone(),
            trust.clone(),
            methods.join("+"),
            pinned.clone().unwrap_or_else(|| "-".to_owned()),
            installed.clone().unwrap_or_else(|| "-".to_owned()),
        ]);
        values.push(json!({
            "id": spec.id, "name": spec.name, "trust": trust, "methods": methods,
            "pinned_version": pinned, "installed_version": installed,
        }));
    }
    if as_json {
        writeln!(term.out, "{}", serde_json::to_string_pretty(&values)?)?;
    } else {
        table(term.out, &rows)?;
    }
    Ok(())
}
