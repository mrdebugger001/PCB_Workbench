use super::*;
use sexp::Node;

#[derive(Debug)]
pub struct Project {
    pub(crate) graph: graph::Graph,
    pub source: PathBuf,
    pub root: PathBuf,
    pub id: String,
    pub revision: String,
    pub sch: Option<PathBuf>,
    pub pcb: Option<PathBuf>,
    pub files: BTreeMap<PathBuf, String>,
    pub external: BTreeMap<PathBuf, String>,
    pub rows: BTreeMap<String, Vec<Value>>,
    pub warnings: BTreeSet<String>,
    pub missing: BTreeSet<String>,
    seen: BTreeSet<PathBuf>,
    requests: BTreeSet<(String, String)>,
    models: BTreeSet<String>,
}
pub fn resolve(input: &Path) -> Result<PathBuf> {
    let p = dunce::canonicalize(input)
        .with_context(|| format!("missing_dependency: {}", input.display()))?;
    if p.is_file() {
        ensure!(
            matches!(
                p.extension().and_then(|x| x.to_str()),
                Some("kicad_pro" | "kicad_pcb" | "kicad_sch")
            ),
            "unsupported_input: expected a native KiCad file"
        );
        return Ok(p);
    }
    let mut projects = vec![];
    let mut others = BTreeMap::new();
    for f in fs::read_dir(&p)? {
        let f = f?;
        let path = f.path();
        if !f.file_type()?.is_file() {
            continue;
        }
        match path.extension().and_then(|x| x.to_str()) {
            Some("kicad_pro") => projects.push(path),
            Some("kicad_sch" | "kicad_pcb") => {
                others.insert(path.with_extension(""), path);
            }
            _ => (),
        }
    }
    if projects.is_empty() {
        projects.extend(others.into_values())
    }
    projects.sort();
    ensure!(
        !projects.is_empty(),
        "missing_dependency: no KiCad project in {}",
        p.display()
    );
    ensure!(
        projects.len() == 1,
        "ambiguous_project: choose a file from {}",
        json!(projects)
    );
    Ok(projects.remove(0))
}
fn properties(n: &Node) -> BTreeMap<String, String> {
    n.all("property")
        .map(|p| (p.at(1).into(), p.at(2).into()))
        .collect()
}
fn locked(n: &Node) -> bool {
    n.get("locked").is_some_and(|v| v.at(1) != "no")
        || n.list().iter().skip(1).any(|v| v.atom() == "locked")
}
fn angle(n: &Node) -> Result<f64> {
    let s = n.get("at").map_or("", |a| a.at(3));
    let a = if s.is_empty() { 0. } else { s.parse::<f64>()? };
    ensure!(
        a.is_finite() && a.abs() <= 36000.,
        "parse_error: invalid angle"
    );
    Ok(a)
}
// KiCad has +Y down and positive counter-clockwise rotation. Board pad coordinates
// already include any flip to B.Cu. Round transformed positions only for display.
fn place([x, y]: [i64; 2], [dx, dy]: [i64; 2], a: f64) -> [i64; 2] {
    let (s, c) = a.to_radians().sin_cos();
    [
        x + (dx as f64 * c + dy as f64 * s).round() as i64,
        y + (dy as f64 * c - dx as f64 * s).round() as i64,
    ]
}
fn file_node(path: &Path) -> Result<Node> {
    let bytes = bounded(path, 64 << 20)?;
    sexp::parse(std::str::from_utf8(&bytes)?)
}
fn instance<'a>(item: &'a Node, path: &str, project: &str) -> Option<&'a Node> {
    let instances = item.get("instances")?;
    let within = |p: &'a Node| p.all("path").find(|v| v.at(1) == path);
    instances
        .all("project")
        .filter(|p| p.at(1) == project)
        .find_map(within)
        .or_else(|| instances.all("project").find_map(within))
}
impl Project {
    pub fn open(input: impl AsRef<Path>) -> Result<Self> {
        let source = resolve(input.as_ref())?;
        let root = source.parent().unwrap().to_owned();
        let id = hash(source.with_extension("").to_string_lossy().as_bytes());
        let mut p = Self {
            graph: Default::default(),
            source: source.clone(),
            root,
            id,
            revision: String::new(),
            sch: None,
            pcb: None,
            files: BTreeMap::new(),
            external: BTreeMap::new(),
            rows: BTreeMap::new(),
            missing: BTreeSet::new(),
            warnings: BTreeSet::new(),
            seen: BTreeSet::new(),
            requests: BTreeSet::new(),
            models: BTreeSet::new(),
        };
        for kind in [
            "components",
            "pins",
            "sheets",
            "layers",
            "geometry",
            "zones",
            "texts",
            "artwork",
            "footprints",
            "pads",
            "board_nets",
            "expected_pads",
        ] {
            p.rows.insert(kind.into(), vec![]);
        }
        for ext in ["kicad_pro", "kicad_dru", "kicad_sch", "kicad_pcb"] {
            let path = source.with_extension(ext);
            if path.is_file() {
                let rel = p.include(&path)?;
                match ext {
                    "kicad_pro" => {
                        let v: Value = serde_json::from_slice(&bounded(&path, 8 << 20)?)
                            .context("parse_error: project JSON")?;
                        ensure!(
                            v.is_object(),
                            "parse_error: expected project settings object"
                        );
                        for key in [
                            "/schematic/page_layout_descr_file",
                            "/board/page_layout_descr_file",
                        ] {
                            if let Some(s) = v
                                .pointer(key)
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                p.models.insert(s.to_owned());
                            }
                        }
                    }
                    "kicad_sch" => {
                        p.sch = Some(rel.clone());
                        p.sheet(
                            &rel,
                            "",
                            "1",
                            0,
                            source.file_stem().unwrap().to_string_lossy().as_ref(),
                        )?
                    }
                    "kicad_pcb" => {
                        p.pcb = Some(rel.clone());
                        p.board(&rel)?
                    }
                    _ => (),
                }
            }
        }
        ensure!(
            p.sch.is_some() || p.pcb.is_some(),
            "missing_dependency: project has neither root schematic nor board"
        );
        p.dependencies()?;
        p.graph = graph::Graph::build(&p);
        p.index_expected_pads();
        if !p.rows["expected_pads"].is_empty() {
            p.graph = graph::Graph::build(&p);
        }
        p.revision = hash(serde_json::to_vec(&(&p.files, &p.external, &p.missing))?);
        ensure!(
            p.fresh(),
            "stale_revision: source changed during indexing. Retry open"
        );
        Ok(p)
    }
    pub fn verify(&self, expected: Option<&str>) -> Result<()> {
        ensure!(
            expected.is_none_or(|x| x == self.revision),
            "stale_revision: current revision is {}",
            self.revision
        );
        Ok(())
    }
    fn include(&mut self, path: &Path) -> Result<PathBuf> {
        let full = inside(&self.root, path)?;
        let rel = full.strip_prefix(&self.root)?.to_path_buf();
        ensure!(
            self.files.len() < 4096,
            "unsupported_input: dependency limit"
        );
        ensure!(
            !rel.starts_with(".pcb-deps")
                && self.root.join(path) == full
                && !path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
            "outside_root: nonportable path"
        );
        if !self.files.contains_key(&rel) {
            self.files.insert(rel.clone(), hash_file(&full)?);
        }
        Ok(rel)
    }
    pub fn fresh(&self) -> bool {
        self.files.iter().all(|(f, h)| {
            inside(&self.root, f)
                .and_then(|p| hash_file(&p))
                .is_ok_and(|v| &v == h)
        }) && self
            .external
            .iter()
            .all(|(p, h)| hash_file(p).is_ok_and(|v| &v == h))
            && ["kicad_pro", "kicad_dru", "kicad_sch", "kicad_pcb"]
                .iter()
                .all(|ext| {
                    let f = self.source.with_extension(ext);
                    f.is_file() == self.files.contains_key(Path::new(f.file_name().unwrap()))
                })
            && ["sym-lib-table", "fp-lib-table"]
                .iter()
                .all(|s| self.root.join(s).is_file() == self.files.contains_key(Path::new(s)))
    }
    pub fn summary(&self) -> Value {
        let counts: BTreeMap<_, _> = self.rows.iter().map(|(k, v)| (k, v.len())).collect();
        json!({"id":self.id,"source":self.source,"schematic":self.sch,"board":self.pcb,"counts":counts,"copper_layers":self.copper_layers(),
            "dependencies":self.files.len()+self.external.len(),"missing":self.missing,"partial":!self.warnings.is_empty()||!self.missing.is_empty(),
            "limitations":self.warnings,"units":{"position":"nm","angle":"degrees"},"scope":"Saved files. Board nets are assignments, not verified copper connectivity."})
    }
    fn add(&mut self, kind: &str, v: Value) {
        self.rows.get_mut(kind).unwrap().push(v)
    }
    fn read_design(&mut self, rel: &Path, kind: &str) -> Result<Node> {
        let n = file_node(&self.root.join(rel)).context("parse_error: design syntax")?;
        ensure!(n.name() == kind, "parse_error: expected {kind}");
        let version = n
            .val("version")
            .parse::<u32>()
            .context("parse_error: missing format version")?;
        ensure!(
            (20200101..=20260206).contains(&version),
            "unsupported_version: {version}"
        );
        for item in n.list().iter().skip(1) {
            match item.name() {
                "version" | "generator" | "generator_version" | "uuid" | "paper"
                | "lib_symbols" | "symbol" | "sheet" | "sheet_instances" | "symbol_instances"
                | "wire" | "junction" | "no_connect" | "text" | "text_box" | "label"
                | "global_label" | "hierarchical_label" | "bus" | "bus_entry" | "bus_alias"
                | "title_block" | "embedded_fonts" | "embedded_files" | "image" | "polyline"
                | "rectangle" | "circle" | "arc" | "rule_area" | "general" | "layers" | "setup"
                | "net" | "footprint" | "segment" | "via" | "gr_line" | "gr_rect" | "gr_text"
                | "dimension" | "group" | "target" | "zone" | "gr_arc" | "gr_circle"
                | "gr_poly" | "gr_text_box" | "teardrop" | "generated" | "net_class" => (),
                k => {
                    self.warnings
                        .insert(format!("Unindexed item {k} in {}", rel.display()));
                }
            }
        }
        n.walk(&mut |x| {
            if matches!(x.name(), "at" | "start" | "end" | "size" | "width" | "xy")
                && [x.at(1), x.at(2)]
                    .iter()
                    .any(|v| v.len() > 6 && sexp::decimal(v).is_ok_and(|(_, rounded)| rounded))
            {
                self.warnings.insert(
                    "Display coordinates rounded to the nearest nm. KiCad uses original precision."
                        .into(),
                );
            }
            if x.name() == "model" && !x.at(1).is_empty() {
                self.models.insert(x.at(1).into());
            }
        });
        Ok(n)
    }
    fn sheet(
        &mut self,
        rel: &Path,
        parent: &str,
        page: &str,
        depth: usize,
        plot: &str,
    ) -> Result<()> {
        ensure!(
            depth < 32 && self.rows["sheets"].len() < 1024 && self.seen.insert(rel.into()),
            "parse_error: cyclic or oversized hierarchy"
        );
        let n = self.read_design(rel, "kicad_sch")?;
        let path = if parent.is_empty() {
            format!("/{}", n.val("uuid"))
        } else {
            parent.to_owned()
        };
        let project = self
            .source
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        self.add("sheets",json!({"id":format!("{}:{path}",self.id),"sheet":path,"document":rel,"page":page,"plot_stem":plot,"uuid":n.val("uuid")}));
        for item in n.all("symbol") {
            let props = properties(item);
            let inst = instance(item, &path, &project);
            let reference = inst
                .map(|i| i.val("reference"))
                .or_else(|| props.get("Reference").map(String::as_str))
                .unwrap_or("");
            let uuid = item.val("uuid");
            ensure!(!uuid.is_empty(), "parse_error: symbol without UUID");
            let id = format!("{}:{path}/{uuid}", self.id);
            let loc = item.point("at")?;
            let rot = angle(item)?;
            let mirror = item.val("mirror");
            let lib = item.val("lib_id");
            self.requests.insert(("sym".into(), lib.into()));
            if let Some(fp) = props.get("Footprint").filter(|x| !x.is_empty()) {
                self.requests.insert(("fp".into(), fp.clone()));
            }
            self.add("components",json!({"id":id,"sheet":path,"document":rel,"uuid":uuid,"reference":reference,"value":props.get("Value"),"footprint":props.get("Footprint"),"lib_id":lib,"properties":props,"position_nm":loc,"angle_deg":rot,"mirror":mirror,"unit":item.val("unit")}));
            let def = n
                .get("lib_symbols")
                .and_then(|l| l.all("symbol").find(|s| s.at(1) == lib));
            let unit = item.val("unit");
            let mut pins = BTreeMap::new();
            if let Some(def) = def {
                for sym in def.all("symbol") {
                    if sym
                        .at(1)
                        .rsplit('_')
                        .nth(1)
                        .is_some_and(|s| s != unit && s != "0")
                    {
                        continue;
                    }
                    for pin in sym.all("pin") {
                        if let (Some(origin), Some([x, y])) = (loc, pin.point("at")?) {
                            let [dx, dy] = place([0, 0], [x, -y], rot);
                            let local = [
                                if mirror == "y" { -dx } else { dx },
                                if mirror == "x" { -dy } else { dy },
                            ];
                            pins.insert(
                                pin.val("number"),
                                (pin.val("name"), place(origin, local, 0.)),
                            );
                        }
                    }
                }
            } else {
                self.missing.insert(format!("Embedded symbol {lib}"));
            }
            for pin in item.all("pin") {
                let meta = pins.get(pin.at(1));
                self.add("pins",json!({"id":format!("{id}/{}",pin.val("uuid")),"parent":id,"unit":unit,"reference":reference,"pin":pin.at(1),"uuid":pin.val("uuid"),"sheet":path,"document":rel,"position_nm":meta.map(|m|m.1),"name":meta.map(|m|m.0)}));
            }
            ensure!(
                self.rows["pins"].len() + self.rows["components"].len() < 300000,
                "unsupported_input: instance limit"
            );
        }
        for item in n.all("sheet") {
            let props = properties(item);
            let file = props
                .iter()
                .find(|(k, _)| k.replace(' ', "").eq_ignore_ascii_case("sheetfile"))
                .context("parse_error: missing sheet file")?
                .1;
            ensure!(
                !Path::new(file).is_absolute()
                    && !Path::new(file)
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                "outside_root: sheet must be project relative"
            );
            let child = rel.parent().unwrap().join(file);
            let next = format!("{path}/{}", item.val("uuid"));
            let page = instance(item, &path, &project).map_or("", |i| i.val("page"));
            if self.root.join(&child).is_file() {
                ensure!(
                    !Path::new(file).is_absolute(),
                    "outside_root: absolute sheet path not portable"
                );
                let child = self.include(&child)?;
                let name = props
                    .iter()
                    .find(|(k, _)| k.replace(' ', "").eq_ignore_ascii_case("sheetname"))
                    .context("parse_error: missing sheet name")?
                    .1;
                self.sheet(&child, &next, page, depth + 1, &format!("{plot}-{name}"))?
            } else {
                self.missing.insert(file.clone());
            }
        }
        self.seen.remove(rel);
        Ok(())
    }
    fn board(&mut self, rel: &Path) -> Result<()> {
        let n = self.read_design(rel, "kicad_pcb")?;
        if let Some(layers) = n.get("layers") {
            for layer in layers.list().iter().skip(1) {
                self.add("layers",json!({"id":format!("{}:layer:{}",self.id,layer.name()),"name":layer.at(1),"type":layer.at(2),"number":layer.name(),"document":rel}));
            }
        }
        if n.get("net").is_none() {
            let mut names = BTreeSet::new();
            n.walk(&mut |v| {
                if v.name() == "net" && !v.at(1).is_empty() {
                    names.insert(v.at(1).to_owned());
                }
            });
            for name in names {
                self.add(
                    "board_nets",
                    json!({"id":format!("{}:net:{name}",self.id),"name":name}),
                );
            }
        }
        for net in n.all("net") {
            self.add("board_nets",json!({"id":format!("{}:net:{}",self.id,net.at(1)),"code":net.at(1),"name":net.at(2)}));
        }
        let codes: BTreeMap<_, _> = n.all("net").map(|net| (net.at(1), net.at(2))).collect();
        let net_name = |g: &Node| {
            codes
                .get(g.val("net"))
                .copied()
                .unwrap_or_else(|| g.val("net"))
                .to_owned()
        };
        let layers = |g: &Node| {
            g.get("layers")
                .map(|v| {
                    v.list()
                        .iter()
                        .skip(1)
                        .map(|l| l.atom().to_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let drill = |g: &Node| {
            g.get("drill")
                .map(|d| sexp::nm(d.at(if d.at(1) == "oval" { 2 } else { 1 })))
                .transpose()
        };
        for item in n.all("footprint") {
            let props = properties(item);
            let reference = props.get("Reference");
            let id = format!("{}:pcb/{}", self.id, item.val("uuid"));
            let loc = item.point("at")?;
            let a = angle(item)?;
            let layer = item.val("layer");
            self.requests.insert(("fp".into(), item.at(1).into()));
            self.add("footprints",json!({"id":id,"uuid":item.val("uuid"),"document":rel,"reference":reference,"value":props.get("Value"),"properties":props,"path":item.val("path"),"layer":layer,"footprint":item.at(1),"position_nm":loc,"angle_deg":a,"mirrored":layer.starts_with("B."),"locked":locked(item),"net_tie":item.get("net_tie_pad_groups").is_some()}));
            if let Some(o) = loc {
                for g in item.list().iter().filter(|v| {
                    matches!(
                        v.name(),
                        "fp_line" | "fp_rect" | "fp_circle" | "fp_poly" | "fp_arc"
                    )
                }) {
                    let mut path = Vec::new();
                    let kind = g.name();
                    if kind == "fp_poly" {
                        if let Some(pts) = g.get("pts") {
                            for xy in pts.all("xy") {
                                path.push([sexp::nm(xy.at(1))?, sexp::nm(xy.at(2))?]);
                            }
                            if let Some(first) = path.first() {
                                path.push(*first);
                            }
                        }
                    } else if let (Some(start), Some(end)) = (
                        g.point(if kind == "fp_circle" {
                            "center"
                        } else {
                            "start"
                        })?,
                        g.point("end")?,
                    ) {
                        if kind == "fp_rect" {
                            path.extend([
                                start,
                                [end[0], start[1]],
                                end,
                                [start[0], end[1]],
                                start,
                            ]);
                        } else if kind == "fp_arc" {
                            if let Some(mid) = g.point("mid")? {
                                path.extend([start, mid, end]);
                            }
                        } else {
                            path.extend([start, end]);
                        }
                    }
                    if path.len() < 2 {
                        continue;
                    }
                    let points: Vec<_> = path.into_iter().map(|v| place(o, v, a)).collect();
                    let width = g
                        .get("stroke")
                        .and_then(|s| s.get("width"))
                        .map(|w| sexp::nm(w.at(1)))
                        .transpose()?
                        .unwrap_or_default();
                    self.add("artwork",json!({"id":format!("{id}/{}",g.val("uuid")),"document":rel,"reference":reference,"type":kind,"layer":g.val("layer"),"position_nm":points[0],"points_nm":points,"width_nm":width,"uuid":g.val("uuid")}));
                }
                for z in item.all("zone") {
                    // KiCad stores footprint rule area vertices in board coordinates.
                    self.contours(z, rel, &net_name(z), layers(z))?;
                }
            }
            for pad in item.all("pad") {
                let pos = loc.zip(pad.point("at")?).map(|(o, p)| place(o, p, a));
                let net = pad.get("net").map(|n| {
                    if n.at(2).is_empty() {
                        codes.get(n.at(1)).copied().unwrap_or(n.at(1))
                    } else {
                        n.at(2)
                    }
                });
                self.add("pads",json!({"id":format!("{id}/{}",pad.val("uuid")),"uuid":pad.val("uuid"),"parent":id,"mount":pad.at(2),"locked":locked(pad),"reference":reference,"pin":pad.at(1),"shape":pad.at(3),"layers":layers(pad),"drill_nm":drill(pad)?,"layer":layer,"document":rel,"position_nm":pos,"angle_deg":angle(pad)?,"size_nm":pad.point("size")?,"board_net":net}));
            }
        }
        for g in n.list() {
            let ty = g.name();
            if ty == "zone" || ty == "gr_poly" {
                self.contours(g, rel, &net_name(g), layers(g))?;
                continue;
            }
            if ty == "gr_text" {
                self.add("texts",json!({"id":format!("{}:pcb/{}",self.id,g.val("uuid")),"document":rel,"uuid":g.val("uuid"),"type":"gr_text","value":g.at(1),"position_nm":g.point("at")?,"angle_deg":angle(g)?,"layer":g.val("layer")}));
                continue;
            }
            if !matches!(ty, "segment" | "via" | "gr_rect" | "gr_line") {
                if matches!(ty, "arc" | "gr_arc" | "gr_circle") {
                    self.warnings
                        .insert(format!("{ty} rendered by KiCad only, no bounds"));
                }
                continue;
            }
            let Some(start) = g.point(if ty == "via" { "at" } else { "start" })? else {
                continue;
            };
            let end = g.point("end")?.unwrap_or(start);
            let width = if ty == "via" {
                g.val("size")
            } else if let Some(s) = g.get("stroke") {
                s.val("width")
            } else {
                g.val("width")
            };
            let r = if width.is_empty() {
                0
            } else {
                (sexp::nm(width)? + 1) / 2
            };
            let bbox = [
                start[0].min(end[0]) - r,
                start[1].min(end[1]) - r,
                start[0].max(end[0]) + r,
                start[1].max(end[1]) + r,
            ];
            self.add("geometry",json!({"id":format!("{}:pcb/{}",self.id,g.val("uuid")),"uuid":g.val("uuid"),"document":rel,"type":ty,"layer":g.val("layer"),"layers":layers(g),"width_nm":if width.is_empty(){0}else{sexp::nm(width)?},"drill_nm":drill(g)?,"board_net":net_name(g),"start_nm":start,"end_nm":end,"bounds_nm":bbox,"locked":locked(g)}));
        }
        Ok(())
    }
    fn contours(&mut self, g: &Node, rel: &Path, net: &str, layers: Vec<String>) -> Result<()> {
        let mut polygons = g.all("polygon").collect::<Vec<_>>();
        if g.name() == "gr_poly" {
            polygons.push(g)
        }
        for (i, poly) in polygons.iter().enumerate() {
            let Some(pts) = poly.get("pts") else { continue };
            let mut points = Vec::new();
            for xy in pts.all("xy") {
                let p = [sexp::nm(xy.at(1))?, sexp::nm(xy.at(2))?];
                points.push(p);
            }
            if pts.get("arc").is_some() {
                self.warnings
                    .insert("Arc contours simplified in layout. Check KiCad plot.".into());
            }
            if points.len() < 3 {
                continue;
            }
            self.add("zones",json!({"id":format!("{}:pcb/{}/{}",self.id,g.val("uuid"),i),"document":rel,"uuid":g.val("uuid"),"type":g.name(),"layer":g.val("layer"),"layers":layers,"keepout":g.get("keepout").is_some(),"board_net":net,"position_nm":points[0],"points_nm":points}));
        }
        Ok(())
    }
    fn dependencies(&mut self) -> Result<()> {
        let data = locate(false).and_then(|p| Some(p.parent()?.parent()?.join("share/kicad")));
        let requests = std::mem::take(&mut self.requests);
        for kind in ["sym", "fp"] {
            let table = self.root.join(format!("{kind}-lib-table"));
            let mut libs = BTreeMap::new();
            if table.is_file() {
                self.include(&table)?;
                for lib in file_node(&table)?.all("lib") {
                    libs.insert(lib.val("name").to_owned(), lib.val("uri").to_owned());
                }
            }
            for (_, request) in requests.iter().filter(|(k, _)| k == kind) {
                let Some((nick, name)) = request.split_once(':') else {
                    self.warnings
                        .insert(format!("No library identifier for {request}"));
                    continue;
                };
                let mut uri = libs.get(nick).cloned().unwrap_or_else(|| {
                    if kind == "sym" {
                        format!("${{KICAD10_SYMBOL_DIR}}/{nick}.kicad_sym")
                    } else {
                        format!("${{KICAD10_FOOTPRINT_DIR}}/{nick}.pretty")
                    }
                });
                if kind == "fp" {
                    uri.push_str(&format!("/{name}.kicad_mod"))
                }
                self.models.insert(uri);
            }
        }
        for uri in std::mem::take(&mut self.models) {
            if uri.starts_with("kicad-embed://") {
                continue;
            }
            let mut s = uri.replace("${KIPRJMOD}/", "").replace("${KIPRJMOD}\\", "");
            let mut ext = None;
            for (key, sub) in [
                ("SYMBOL_DIR", "symbols"),
                ("FOOTPRINT_DIR", "footprints"),
                ("3DMODEL_DIR", "3dmodels"),
            ] {
                for ver in [8, 9, 10] {
                    let tag = format!("${{KICAD{ver}_{key}}}");
                    if let Some(tail) = s.strip_prefix(&tag)
                        && let Some(d) = &data
                    {
                        let base = d.join(sub);
                        s = tail.trim_start_matches(['\\', '/']).to_owned();
                        ext = Some(base);
                    }
                }
            }
            if Path::new(&s)
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                bail!("outside_root: dependency must be under project or installed KiCad data");
            }
            if Path::new(&s).is_absolute() || s.contains("${") {
                self.missing
                    .insert(format!("Unresolved or nonportable path {uri}"));
                continue;
            }
            if let Some(base) = ext {
                if let Ok(p) = inside(&base, Path::new(&s))
                    && p.is_file()
                {
                    self.external.insert(p.clone(), hash_file(&p)?);
                } else {
                    self.missing.insert(uri);
                }
            } else if self.root.join(&s).is_file() {
                self.include(Path::new(&s))?;
            } else {
                self.missing.insert(uri);
            }
        }
        Ok(())
    }
    pub fn capture(&self, cancel: &Cancel) -> Result<tempfile::TempDir> {
        let temp = tempfile::tempdir()?;
        fs::create_dir_all(cache_dir())?;
        let data = locate(false).and_then(|p| Some(p.parent()?.parent()?.join("share/kicad")));
        for (rel, h) in self.files.iter().chain(&self.external) {
            cancel.check()?;
            let (src, dest) = if rel.is_absolute() {
                let installed = data
                    .as_ref()
                    .context("missing_dependency: KiCad data folder")?;
                let relative = rel
                    .strip_prefix(installed)
                    .context("outside_root: KiCad data file")?;
                (
                    inside(installed, relative)?,
                    temp.path().join(".pcb-deps").join(relative),
                )
            } else {
                (inside(&self.root, rel)?, temp.path().join(rel))
            };
            fs::create_dir_all(dest.parent().unwrap())?;
            let cached = cache_dir().join(format!("blob-{h}"));
            if !hash_file(&cached).is_ok_and(|v| v == *h) {
                let mut tmp = tempfile::NamedTempFile::new_in(cache_dir())?;
                std::io::copy(&mut fs::File::open(&src)?, &mut tmp)?;
                ensure!(
                    hash_file(tmp.path())? == *h,
                    "stale_revision: input changed during capture"
                );
                tmp.persist(&cached)?;
            }
            if fs::copy(&cached, &dest).is_err() {
                fs::copy(&src, &dest)?;
            }
            ensure!(hash_file(&dest)? == *h, "stale_revision: snapshot mismatch");
        }
        ensure!(self.fresh(), "stale_revision: input changed during capture");
        let _ = trim_cache(false);
        Ok(temp)
    }
    pub fn query(&self, kind: &str, page: &Page) -> Result<Value> {
        let rows = self
            .rows
            .get(kind)
            .context("unsupported_operation: unknown query kind")?;
        Ok(page.select(rows.iter()))
    }
}
// Only use the exact project table and already indexed, revision-bound library.
// A projected site is a navigation hint, never conductive geometry.
impl Project {
    fn index_expected_pads(&mut self) {
        let table = Path::new("fp-lib-table");
        if !self.files.contains_key(table) {
            return;
        }
        let Ok(t) = file_node(&self.root.join(table)) else {
            return;
        };
        let mut parts = BTreeMap::new();
        let mut sites = Vec::new();
        for pin in &self.rows["pins"] {
            let (Some(r), Some(n)) = (pin["reference"].as_str(), pin["pin"].as_str()) else {
                continue;
            };
            if n.is_empty()
                || self.terminal_rows(r, n, "pins").len() != 1
                || !self.terminal_rows(r, n, "pads").is_empty()
            {
                continue;
            }
            let Some(fp) = self.footprint_for_pin(pin) else {
                continue;
            };
            if fp["layer"] != "F.Cu" || fp["net_tie"] == true {
                continue;
            }
            let Some((lib, name)) = fp["footprint"].as_str().and_then(|s| s.split_once(':')) else {
                continue;
            };
            let mut entries = t
                .all("lib")
                .filter(|l| l.val("name") == lib && l.val("type") == "KiCad");
            let Some(entry) = entries.next() else {
                continue;
            };
            if entries.next().is_some() {
                continue;
            }
            let uri = entry.val("uri");
            let rel = Path::new(uri.strip_prefix("${KIPRJMOD}/").unwrap_or(uri))
                .join(format!("{name}.kicad_mod"));
            if !self.files.contains_key(&rel) {
                continue;
            }
            let part = parts
                .entry(rel.clone())
                .or_insert_with(|| file_node(&self.root.join(&rel)).ok());
            let Some(part) = part else { continue };
            if part.name() != "footprint" || part.at(1) != name {
                continue;
            }
            let mut pads = part
                .all("pad")
                .filter(|p| p.at(1) == n && p.at(2) != "np_thru_hole");
            let Some(pad) = pads.next() else { continue };
            if pads.next().is_some() {
                continue;
            }
            let (Some(origin), Ok(Some(local)), Some(angle)) =
                (coordinates(fp), pad.point("at"), fp["angle_deg"].as_f64())
            else {
                continue;
            };
            sites.push(json!({"id":format!("expected:{}",pin["id"].as_str().unwrap()),"type":"expected_pad",
                "reference":r,"pin":n,"pin_id":pin["id"],"parent":fp["id"],"document":self.pcb,
                "library":rel,"library_hash":self.files[&rel],"position_nm":place(origin,local,angle)}));
        }
        self.rows.insert("expected_pads".into(), sites);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn footprint_keepouts_are_absolute_but_graphics_are_local() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("offset.kicad_pcb");
        fs::write(
            &path,
            r#"(kicad_pcb (version 20260206) (layers (0 "F.Cu" signal))
          (footprint "test" (layer "F.Cu") (uuid "a") (at 126 6.75 90)
            (fp_line (start 1 0)(end 3 0)(layer "F.SilkS")(uuid "b"))
            (zone (layers "F.Cu") (uuid "c") (keepout (tracks not_allowed))
              (polygon (pts (xy 102 0)(xy 150 0)(xy 150 -21)(xy 102 -21))))))"#,
        )
        .unwrap();
        let p = Project::open(path).unwrap();
        assert_eq!(p.rows["zones"][0]["position_nm"], json!([102000000, 0]));
        assert_eq!(
            p.rows["artwork"][0]["position_nm"],
            json!([126000000, 5750000])
        );
    }
    #[test]
    fn rotation_keeps_board_origin() {
        assert_eq!(
            place([50000000, 50000000], [-2000000, 0], 90.),
            [50000000, 52000000]
        );
    }
}
