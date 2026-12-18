//! Immutable row indices. Non-unique identifiers are never resolved by row order.
use super::*;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
struct Row(&'static str, usize);

#[derive(Debug, Default)]
pub(crate) struct Graph {
    ids: HashMap<String, Option<Row>>,
    board: HashMap<String, Option<Row>>,
    terminals: HashMap<String, HashMap<String, Vec<Row>>>,
    footprints: HashMap<String, Option<Row>>,
    nets: HashMap<String, Vec<Row>>,
    anchors: BTreeMap<Point, Vec<Row>>,
}

fn unique(map: &mut HashMap<String, Option<Row>>, key: &Value, row: Row) {
    if let Some(key) = key.as_str().filter(|k| !k.is_empty()) {
        map.entry(key.to_owned())
            .and_modify(|r| *r = None)
            .or_insert(Some(row));
    }
}

impl Graph {
    pub(crate) fn build(p: &Project) -> Self {
        let mut g = Self::default();
        for kind in [
            "components",
            "pins",
            "sheets",
            "layers",
            "pads",
            "geometry",
            "zones",
            "texts",
            "artwork",
            "footprints",
            "board_nets",
            "expected_pads",
        ] {
            for (idx, v) in p.rows[kind].iter().enumerate() {
                let row = Row(kind, idx);
                unique(&mut g.ids, &v["id"], row);
                if kind == "footprints" {
                    unique(&mut g.footprints, &v["reference"], row);
                }
                if matches!(kind, "pads" | "footprints" | "geometry") {
                    unique(&mut g.board, &v["uuid"], row);
                }
                if matches!(kind, "pins" | "pads" | "expected_pads")
                    && let (Some(r), Some(n)) = (v["reference"].as_str(), v["pin"].as_str())
                {
                    g.terminals
                        .entry(r.into())
                        .or_default()
                        .entry(n.into())
                        .or_default()
                        .push(row);
                }
                if matches!(kind, "pads" | "geometry" | "zones")
                    && let Some(net) = v["board_net"].as_str().filter(|s| !s.is_empty())
                {
                    g.nets.entry(net.into()).or_default().push(row);
                }
                if matches!(kind, "pads" | "geometry")
                    && let Some(a) = coordinates(v)
                {
                    g.anchors.entry(a).or_default().push(row);
                    if let Ok(b) = serde_json::from_value::<Point>(v["end_nm"].clone())
                        && b != a
                    {
                        g.anchors.entry(b).or_default().push(row);
                    }
                }
            }
        }
        g
    }
}

impl Project {
    fn row(&self, r: Row) -> &Value {
        &self.rows[r.0][r.1]
    }
    pub fn item(&self, id: &str) -> Result<&Value> {
        let r = self
            .graph
            .ids
            .get(id)
            .context("item_not_found: use query to list IDs")?;
        Ok(self.row(r.context("ambiguous_item: duplicate native ID")?))
    }
    pub fn board_item(&self, uuid: &str) -> Option<&Value> {
        Some(self.row((*self.graph.board.get(uuid)?)?))
    }
    pub fn net_items(&self, net: &str) -> impl Iterator<Item = &Value> {
        self.graph
            .nets
            .get(net)
            .into_iter()
            .flatten()
            .map(|r| self.row(*r))
    }
    pub fn anchors_at(&self, point: Point) -> impl Iterator<Item = &Value> {
        self.graph
            .anchors
            .get(&point)
            .into_iter()
            .flatten()
            .map(|r| self.row(*r))
    }
    pub fn terminal_rows(&self, reference: &str, number: &str, kind: &str) -> Vec<&Value> {
        self.graph
            .terminals
            .get(reference)
            .and_then(|pins| pins.get(number))
            .into_iter()
            .flatten()
            .filter(|r| r.0 == kind)
            .map(|r| self.row(*r))
            .collect()
    }
    pub fn footprint_for_pin(&self, pin: &Value) -> Option<&Value> {
        let part = self.item(pin["parent"].as_str()?).ok()?;
        let fp = self.row((*self.graph.footprints.get(pin["reference"].as_str()?)?)?);
        let path = format!("{}/{}", part["sheet"].as_str()?, part["uuid"].as_str()?);
        let board_path = fp["path"].as_str()?.trim_start_matches('/');
        if board_path.is_empty()
            || !(path.trim_start_matches('/') == board_path
                || path
                    .trim_start_matches('/')
                    .split_once('/')
                    .is_some_and(|(_, suffix)| suffix == board_path))
        {
            return None;
        }
        (part["footprint"].as_str().is_some_and(|v| !v.is_empty())
            && part["footprint"] == fp["footprint"])
            .then_some(fp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn twin() -> Project {
        Project::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01_Twin_RC")).unwrap()
    }

    #[test]
    fn r2_terminal_resolves_to_its_instance_and_trace_endpoint() {
        let p = twin();
        let [pin] = p.terminal_rows("R2", "2", "pins")[..] else {
            panic!("missing unique R2.2")
        };
        let [pad] = p.terminal_rows("R2", "2", "pads")[..] else {
            panic!("missing unique R2 pad 2")
        };
        assert_eq!(p.footprint_for_pin(pin).unwrap()["id"], pad["parent"]);
        assert_eq!(pad["board_net"], "/OUT1");
        assert!(p.terminal_rows("R2", "2", "expected_pads").is_empty());
        let at = coordinates(pad).unwrap();
        let track = p.anchors_at(at).find(|r| r["type"] == "segment").unwrap();
        assert_eq!(track["board_net"], pad["board_net"]);
        let end = serde_json::from_value(track["end_nm"].clone()).unwrap();
        assert!(p.anchors_at(end).any(|r| r["id"] == track["id"]));
        assert!(p.net_items("/OUT1").any(|r| r == pad));
        assert!(!p.net_items("/RET1").any(|r| r == pad));
    }

    #[test]
    fn duplicate_ids_and_wrong_sheet_path_do_not_cross_probe() {
        let mut p = twin();
        let key = p.terminal_rows("R2", "2", "pads")[0].clone();
        p.rows.get_mut("pads").unwrap().push(key.clone());
        for fp in p.rows.get_mut("footprints").unwrap() {
            if fp["reference"] == "R2" {
                fp["path"] = json!("/unrelated/symbol");
            }
        }
        p.graph = Graph::build(&p);
        assert!(p.item(key["id"].as_str().unwrap()).is_err());
        assert!(p.board_item(key["uuid"].as_str().unwrap()).is_none());
        assert!(
            p.footprint_for_pin(p.terminal_rows("R2", "2", "pins")[0])
                .is_none()
        );
    }
}
