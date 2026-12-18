use super::*;
// KiCad component labels may use the unit prefix as a decimal point.
// Deck literals follow the simulator's separate finite SI number grammar.
fn schematic_value(s: &str, kind: char) -> Result<f64> {
    let s = s.trim();
    let s = match kind {
        'R' => s.strip_suffix('Ω').or_else(|| s.strip_suffix("ohm")),
        'C' => s.strip_suffix('F'),
        _ => bail!("model_mismatch: unsupported component"),
    }
    .unwrap_or(s)
    .trim_end();
    let x = if let Ok(x) = s.parse::<f64>() {
        x
    } else {
        let (i, prefix) = s
            .char_indices()
            .find(|(_, c)| !c.is_ascii_digit() && *c != '.')
            .context("model_mismatch: invalid schematic value")?;
        let (scale, suffix) = match prefix {
            'p' => (1e-12, "p"),
            'n' => (1e-9, "n"),
            'u' => (1e-6, "u"),
            'µ' => (1e-6, "µ"),
            'm' if s[i..].starts_with("meg") => (1e6, "meg"),
            'm' => (1e-3, "m"),
            'k' | 'K' => (1e3, "k"),
            'M' => (1e6, "M"),
            'R' if kind == 'R' => (1., "R"),
            _ => bail!("model_mismatch: unsupported value {s}"),
        };
        let (base, fraction) = (&s[..i], &s[i + suffix.len()..]);
        ensure!(
            !base.is_empty()
                && fraction.bytes().all(|b| b.is_ascii_digit())
                && (fraction.is_empty() || !base.contains('.') && suffix != "meg"),
            "model_mismatch: ambiguous value {s}"
        );
        let numeric = if fraction.is_empty() {
            base.to_owned()
        } else {
            format!("{base}.{fraction}")
        };
        numeric
            .parse::<f64>()
            .context("model_mismatch: invalid value")?
            * scale
    };
    ensure!(
        x.is_finite() && x > 0.,
        "model_mismatch: invalid passive value"
    );
    Ok(x)
}
pub fn verify_component_values(p: &Project, spec: &Simulation, body: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    for (element, id) in &spec.component_bindings {
        ensure!(
            seen.insert(id),
            "model_mismatch: duplicate component binding"
        );
        let row = p.rows["components"]
            .iter()
            .find(|r| r["id"] == *id)
            .context("model_mismatch: unknown component ID")?;
        let line = body
            .lines()
            .map(str::split_whitespace)
            .find(|t| t.clone().next() == Some(element.as_str()))
            .context("model_mismatch: missing deck element")?
            .collect::<Vec<_>>();
        ensure!(
            line.len() == 4 && element.starts_with(['R', 'C']),
            "unsupported_input: bind R or C values only"
        );
        let kind = element.chars().next().unwrap();
        ensure!(
            row["reference"]
                .as_str()
                .is_some_and(|r| r.starts_with(kind)),
            "model_mismatch: wrong passive type"
        );
        let actual = spec
            .parameters
            .get(line[3])
            .copied()
            .map(Ok)
            .unwrap_or_else(|| simulation::number(line[3]))?;
        let expected = schematic_value(
            row["value"]
                .as_str()
                .context("model_mismatch: missing schematic value")?,
            kind,
        )?;
        ensure!(
            actual.is_finite() && (actual - expected).abs() <= 1e-12 * expected.abs().max(1e-12),
            "model_mismatch: {} schematic value {} differs from deck {}",
            row["reference"],
            expected,
            actual
        );
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_units() {
        assert_eq!(schematic_value("1k", 'R').unwrap(), 1000.);
        assert_eq!(schematic_value("1µ", 'C').unwrap(), 1e-6);
        assert_eq!(schematic_value("2k2", 'R').unwrap(), 2200.);
        assert_eq!(schematic_value("2k2 Ω", 'R').unwrap(), 2200.);
        for label in ["4n7", "4n7F"] {
            assert!((schematic_value(label, 'C').unwrap() - 4.7e-9).abs() < 1e-22);
        }
        for bad in ["NaN", "1foo", "1.2k3", "2kk", "2k2F", "4n7.1", "0", "inf"] {
            assert!(schematic_value(bad, 'R').is_err(), "{bad}");
        }
        assert!(schematic_value("2k2Ω", 'C').is_err());
        assert!(simulation::number("2k2").is_err());
        assert!(simulation::number("4n7").is_err());
    }
}

#[cfg(test)]
mod regression {
    use super::*;
    #[test]
    fn rejects_updated_revision_with_old_model_value() {
        let p =
            Project::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/pair")).unwrap();
        let row = p.rows["components"]
            .iter()
            .find(|r| r["reference"] == "R2")
            .unwrap();
        let spec:Simulation=serde_json::from_value(json!({"revision":p.revision,"deck":"divider.cir","analysis":{"kind":"op"},"pin_map":{"R2":["out","0"]},"observe":["out"],"component_bindings":{"R2":row["id"]}})).unwrap();
        assert!(verify_component_values(&p, &spec, "R2 out 0 1000").is_ok());
        assert!(
            verify_component_values(&p, &spec, "R2 out 0 9000")
                .unwrap_err()
                .to_string()
                .contains("model_mismatch")
        );
    }
}
