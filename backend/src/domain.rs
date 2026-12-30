//! Pure domain logic (no I/O) so it is easy to unit-test.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

// ---------- planned vs available material check ----------

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct PlannedMaterial {
    /// Slicer-assigned slot, if known: [unit_index, slot_index].
    pub slot: Option<(i64, i64)>,
    pub material_class: String,
    pub color_hex: Option<String>,
    pub required_g: f64,
}

#[derive(Clone, Debug)]
pub struct BayContents {
    pub unit_index: i64,
    pub slot_index: i64,
    pub material_class: Option<String>,
    pub color_hex: Option<String>,
    pub remaining: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus { Ok, Low, Mismatch, Missing }

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct MaterialCheckLine {
    pub planned: PlannedMaterial,
    pub status: CheckStatus,
    pub matched_slot: Option<(i64, i64)>,
    pub available_g: Option<f64>,
    pub message: String,
}

/// Compare each planned material to bay contents. If `slot` is given it must be used;
/// otherwise the first bay with the same class (and most remaining) is chosen.
pub fn check_materials(planned: &[PlannedMaterial], bays: &[BayContents]) -> Vec<MaterialCheckLine> {
    planned.iter().map(|p| {
        let bay = match p.slot {
            Some((u, s)) => bays.iter().find(|b| b.unit_index == u && b.slot_index == s),
            None => bays.iter()
                .filter(|b| b.material_class.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&p.material_class)))
                .max_by(|a, b| a.remaining.unwrap_or(0.0).total_cmp(&b.remaining.unwrap_or(0.0))),
        };
        let (status, matched, avail, message) = match bay {
            None => (CheckStatus::Missing, None, None, format!("no {} loaded", p.material_class)),
            Some(b) => match &b.material_class {
                None => (CheckStatus::Missing, Some((b.unit_index, b.slot_index)), None, "slot is empty".to_owned()),
                Some(c) if !c.eq_ignore_ascii_case(&p.material_class) =>
                    (CheckStatus::Mismatch, Some((b.unit_index, b.slot_index)), b.remaining, format!("slot has {c}, job needs {}", p.material_class)),
                Some(_) => {
                    let rem = b.remaining.unwrap_or(0.0);
                    if rem + 1e-9 < p.required_g {
                        (CheckStatus::Low, Some((b.unit_index, b.slot_index)), Some(rem), format!("{rem:.0} g left, job needs {:.0} g", p.required_g))
                    } else {
                        (CheckStatus::Ok, Some((b.unit_index, b.slot_index)), Some(rem), "enough material".to_owned())
                    }
                }
            },
        };
        MaterialCheckLine { planned: p.clone(), status, matched_slot: matched, available_g: avail, message }
    }).collect()
}

// ---------- profile matching ----------

#[derive(Clone, Debug)]
pub struct MachineCaps {
    pub id: String,
    pub tech_type: String,
    pub capabilities: Value,
}

/// Does a registry-style `machine_match` filter accept this machine?
pub fn machine_matches(filter: &Value, m: &MachineCaps) -> bool {
    let caps = &m.capabilities;
    if let Some(t) = filter.get("tech_type").and_then(Value::as_str) {
        if t != m.tech_type { return false; }
    }
    if let Some(list) = filter.get("enclosure").and_then(Value::as_array) {
        let enc = caps.get("enclosure").and_then(Value::as_str).unwrap_or("none");
        if !list.iter().any(|v| v.as_str() == Some(enc)) { return false; }
    }
    if let Some(want) = filter.get("heated_chamber").and_then(Value::as_bool) {
        let have = caps.pointer("/heated_chamber/active").and_then(Value::as_bool).unwrap_or(false);
        if want != have { return false; }
    }
    if let Some(list) = filter.get("kinematics").and_then(Value::as_array) {
        let k = caps.get("kinematics").and_then(Value::as_str).unwrap_or("");
        if !list.iter().any(|v| v.as_str() == Some(k)) { return false; }
    }
    if let Some(min) = filter.get("min_build_volume_mm").and_then(Value::as_object) {
        for (axis, v) in min {
            let need = v.as_f64().unwrap_or(0.0);
            let have = caps.pointer(&format!("/build_volume_mm/{axis}")).and_then(Value::as_f64).unwrap_or(0.0);
            if have < need { return false; }
        }
    }
    true
}

/// Does the profile's `environment` accept the current ambient conditions?
/// Unknown readings never disqualify; they just don't earn a score.
pub fn environment_score(env: &Value, ambient_c: Option<f64>, humidity: Option<f64>, enclosure_closed: Option<bool>) -> Option<u32> {
    let mut score = 0;
    let mut check = |range: Option<&Value>, reading: Option<f64>| -> bool {
        let Some(r) = range else { return true };
        let Some(x) = reading else { return true };
        let min = r.get("min").and_then(Value::as_f64).unwrap_or(f64::MIN);
        let max = r.get("max").and_then(Value::as_f64).unwrap_or(f64::MAX);
        if x < min || x > max { return false; }
        score += 1;
        true
    };
    if !check(env.get("ambient_temp_c"), ambient_c) { return None; }
    // v1 keys (`humidity_pct`, `enclosure_closed`) and v2 keys (`relative_humidity_pct`, `enclosure_state`).
    if !check(env.get("relative_humidity_pct").or_else(|| env.get("humidity_pct")), humidity) { return None; }
    let want_closed = env.get("enclosure_closed").and_then(Value::as_bool)
        .or_else(|| env.get("enclosure_state").and_then(Value::as_str).map(|v| v == "closed"));
    if let (Some(want), Some(have)) = (want_closed, enclosure_closed) {
        if want != have { return None; }
        score += 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bay(u: i64, s: i64, c: Option<&str>, rem: f64) -> BayContents {
        BayContents { unit_index: u, slot_index: s, material_class: c.map(Into::into), color_hex: None, remaining: Some(rem) }
    }
    fn plan(slot: Option<(i64, i64)>, c: &str, g: f64) -> PlannedMaterial {
        PlannedMaterial { slot, material_class: c.into(), color_hex: None, required_g: g }
    }

    #[test]
    fn check_statuses() {
        let bays = [bay(0, 0, Some("PLA"), 500.0), bay(0, 1, Some("PLA"), 20.0), bay(0, 2, Some("PETG"), 300.0), bay(0, 3, None, 0.0)];
        let r = check_materials(&[
            plan(Some((0, 0)), "PLA", 100.0), plan(Some((0, 1)), "PLA", 100.0),
            plan(Some((0, 2)), "PLA", 10.0), plan(Some((0, 3)), "PLA", 10.0),
            plan(Some((1, 0)), "PLA", 10.0), plan(None, "PETG", 50.0), plan(None, "ABS", 5.0),
        ], &bays);
        let s: Vec<_> = r.iter().map(|l| l.status).collect();
        use CheckStatus::*;
        assert_eq!(s, [Ok, Low, Mismatch, Missing, Missing, Ok, Missing]);
        assert_eq!(r[5].matched_slot, Some((0, 2)));
    }

    fn caps() -> MachineCaps {
        MachineCaps { id: "m".into(), tech_type: "fdm".into(), capabilities: json!({
            "enclosure": "full", "kinematics": "corexy", "heated_chamber": {"active": true}, "build_volume_mm": {"x":350,"y":350,"z":350}
        })}
    }

    #[test]
    fn machine_filter() {
        let m = caps();
        assert!(machine_matches(&json!({"tech_type":"fdm","enclosure":["full"]}), &m));
        assert!(!machine_matches(&json!({"enclosure":["none"]}), &m));
        assert!(machine_matches(&json!({"heated_chamber":true,"min_build_volume_mm":{"x":300}}), &m));
        assert!(!machine_matches(&json!({"min_build_volume_mm":{"z":400}}), &m));
        assert!(!machine_matches(&json!({"tech_type":"sla"}), &m));
    }

    #[test]
    fn env_scoring() {
        let env = json!({"ambient_temp_c":{"min":28},"enclosure_closed":true});
        assert_eq!(environment_score(&env, Some(30.0), None, Some(true)), Some(2));
        assert_eq!(environment_score(&env, Some(20.0), None, Some(true)), None);
        assert_eq!(environment_score(&env, None, None, None), Some(0));
        assert_eq!(environment_score(&json!({}), Some(20.0), None, None), Some(0));
        let v2 = json!({"relative_humidity_pct": {"max": 40}, "enclosure_state": "closed"});
        assert_eq!(environment_score(&v2, None, Some(30.0), Some(true)), Some(2));
        assert_eq!(environment_score(&v2, None, Some(60.0), Some(true)), None);
        assert_eq!(environment_score(&v2, None, None, Some(false)), None);
    }
}
