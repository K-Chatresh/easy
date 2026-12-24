//! easy: compiles Easy (.ez) to C, then to a native binary with the C optimizer.
use std::{collections::HashSet, env, fs, process::{exit, Child, Command}, thread, time::{Duration, Instant}, path::{Path, PathBuf}, collections::hash_map::DefaultHasher, hash::{Hash, Hasher}};
use image::{codecs::ico::{IcoEncoder, IcoFrame}, imageops::FilterType};

struct Button { label: String, x: i32, y: i32, z: i32, w: u32, h: u32, colour: String, shape: String, call: String, line: usize }
struct Window { name: String, buttons: Vec<Button> }
enum Part { Text(String), Var(String) }
enum Action { Say(Vec<Part>), Ask(String), Save(Vec<Part>, String), OpenFile(String), OpenLink(String), OpenWindow(String), Exit, Background(u32), Choose { random: bool, options: Vec<(usize, Action)> } }
struct Func { name: String, vars: Vec<String>, body: Vec<(usize, Action)>, fail: Vec<(usize, Action)> }

type R<T> = Result<T, String>;
fn err<T>(line: usize, msg: impl std::fmt::Display) -> R<T> { Err(format!("line {line}: {msg}")) }

fn ident(s: &str, line: usize) -> R<String> {
    let s = s.trim().trim_end_matches('.');
    let ok = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ok { Ok(s.to_string()) } else { err(line, format!("'{s}' is not a valid name (use letters, digits, _)")) }
}

/// A window name is also its title, so any text is fine. One final full stop is dropped.
fn title(s: &str, line: usize) -> R<String> {
    let s = s.trim();
    let s = s.strip_suffix('.').unwrap_or(s).trim();
    if s.is_empty() { err(line, "the window needs a name") } else { Ok(s.to_string()) }
}

/// Text between `key` and the next space or comma.
fn field<'a>(s: &'a str, key: &str, line: usize) -> R<&'a str> {
    let Some(i) = s.find(key) else { return err(line, format!("missing '{key}'")) };
    let rest = s[i + key.len()..].trim_start();
    Ok(rest.split([' ', ',']).next().unwrap_or(""))
}

fn button(s: &str, line: usize) -> R<Button> {
    // Take the quoted label out first, so words inside it can't be read as settings.
    let (mut label, mut s) = (String::new(), s.to_string());
    if let Some(i) = s.find("named \"") {
        let start = i + "named \"".len();
        let Some(len) = s[start..].find('"') else { return err(line, "missing closing quote after the button name") };
        label = s[start..start + len].to_string();
        s.replace_range(i..start + len + 1, "");
    }
    let s = s.as_str();
    let (Some(a), Some(b)) = (s.find('('), s.find(')')) else { return err(line, "expected (x, y, z)") };
    let n: Vec<i32> = s.get(a + 1..b).unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
    if n.len() != 3 { return err(line, "co-ordinates need three whole numbers") }
    let px = |k| -> R<u32> { field(s, k, line)?.trim_end_matches("px").parse().or_else(|_| err(line, format!("bad number after '{k}'"))) };
    let colour = field(s, "colour:", line)?.to_string();
    if colour.len() != 7 || !colour.starts_with('#') || !colour[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return err(line, "colour must look like #3366FF");
    }
    let Some(i) = s.find("type of button:") else { return err(line, "missing 'type of button:'") };
    let shape = s[i + 15..].trim().to_string();
    Ok(Button { label, x: n[0], y: n[1], z: n[2], h: px("height:")?, w: px("width:")?, colour, shape, call: String::new(), line })
}

/// Parses: "text" + variable + "text"
fn expr(s: &str, line: usize) -> R<Vec<Part>> {
    let (mut parts, mut rest) = (Vec::new(), s.trim());
    loop {
        if let Some(r) = rest.strip_prefix('"') {
            let Some(end) = r.find('"') else { return err(line, "missing closing quote") };
            parts.push(Part::Text(r[..end].to_string()));
            rest = r[end + 1..].trim_start();
        } else {
            let end = rest.find('+').unwrap_or(rest.len());
            parts.push(Part::Var(ident(&rest[..end], line)?));
            rest = &rest[end..];
        }
        if rest.is_empty() { return Ok(parts) }
        let Some(r) = rest.strip_prefix('+') else { return err(line, "expected '+'") };
        rest = r.trim_start();
    }
}

/// "#RRGGBB" as a number.
fn hex_colour(s: &str, line: usize) -> R<u32> {
    let s = s.trim().trim_end_matches('.');
    s.strip_prefix('#').filter(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map_or_else(|| err(line, format!("'{s}' is not a colour: use # and six characters, 0-9 or A-F")), Ok)
}

fn colorref(n: u32) -> String { format!("RGB({}, {}, {})", n >> 16, (n >> 8) & 255, n & 255) }

fn quoted(s: &str, line: usize) -> R<String> {
    match s.trim().strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        Some(t) => Ok(t.to_string()),
        None => err(line, "expected text in \"quotes\""),
    }
}

fn action(s: &str, line: usize) -> R<Action> {
    Ok(if let Some(r) = s.strip_prefix("say ") { Action::Say(expr(r, line)?) }
    else if let Some(r) = s.strip_prefix("ask ") { Action::Ask(ident(r, line)?) }
    else if let Some(r) = s.strip_prefix("save ") {
        let Some((what, to)) = r.rsplit_once(" in ") else { return err(line, "use: save <value> in \"file\"") };
        Action::Save(expr(what, line)?, quoted(to, line)?)
    }
    else if let Some(r) = s.strip_prefix("open the file ") { Action::OpenFile(quoted(r, line)?) }
    else if let Some(r) = s.strip_prefix("open the link ") { Action::OpenLink(quoted(r, line)?) }
    else if let Some(r) = s.strip_prefix("open the window ") { Action::OpenWindow(title(r, line)?) }
    else if s == "exit the app" { Action::Exit }
    else if let Some(r) = s.strip_prefix("change background colour to ").or_else(|| s.strip_prefix("change colour to ")) { Action::Background(hex_colour(r, line)?) }
    else { return err(line, format!("I don't understand '{s}'")) })
}

fn parse(src: &str) -> R<(Vec<Window>, Vec<Func>, bool, bool, u32, Option<String>)> {
    let (mut windows, mut funcs): (Vec<Window>, Vec<Func>) = (vec![], vec![]);
    let (mut backend, mut failing, mut dpi, mut full) = (false, false, false, false);
    let mut background = 0xFFFFFF;
    let (mut icon_on, mut icon_path) = (false, None::<String>);
    let mut in_block = false; // inside "one by one:" or "randomly:"
    for (i, raw) in src.lines().enumerate() {
        let (n, s) = (i + 1, raw.trim());
        // A block closes at "end", or where the next part of the program begins.
        if in_block && ["end", "once the request", "if you have failed", "backend function name:", "["].iter().any(|k| s.starts_with(k)) {
            in_block = false;
            if s.starts_with("end") { continue }
        }
        if s.is_empty() || s.starts_with("//") || s == "start:" || s.starts_with("end") || s.starts_with("ui function name:") { continue }
        if let Some(v) = s.strip_prefix("dpi aware:") {
            if !windows.is_empty() || !funcs.is_empty() { return err(n, "settings go at the top of the file") }
            dpi = match v.trim() { "yes" => true, "no" => false, _ => return err(n, "use 'dpi aware: yes' or 'dpi aware: no'") };
        }
        else if let Some(v) = s.strip_prefix("full screen:") {
            if !windows.is_empty() || !funcs.is_empty() { return err(n, "settings go at the top of the file") }
            full = match v.trim() { "enabled" => true, "disabled" => false, _ => return err(n, "use 'full screen: enabled' or 'full screen: disabled'") };
        }
        else if let Some(v) = s.strip_prefix("app icon enabled:") {
            if !windows.is_empty() || !funcs.is_empty() { return err(n, "settings go at the top of the file") }
            icon_on = match v.trim() { "yes" => true, "no" => false, _ => return err(n, "use 'app icon enabled: yes' or 'app icon enabled: no'") };
        }
        else if let Some(v) = s.strip_prefix("app icon:") {
            if !windows.is_empty() || !funcs.is_empty() { return err(n, "settings go at the top of the file") }
            let v = v.trim().trim_matches('"');
            if v.is_empty() { return err(n, "give the path of an .ico file") }
            icon_path = Some(v.to_string());
        }
        else if s == "[SETTINGS]" {}
        else if s == "[UI]" { backend = false }
        else if s == "[BACKEND]" { backend = true }
        else if !backend {
            if let Some(r) = s.strip_prefix("background colour:") {
                if !windows.is_empty() { return err(n, "'background colour:' goes right after [UI]") }
                background = hex_colour(r, n)?;
                continue;
            }
            if let Some(r) = s.strip_prefix("create a window named ") {
                windows.push(Window { name: title(r, n)?, buttons: vec![] });
                continue;
            }
            let Some(w) = windows.last_mut() else { return err(n, "create a window first") };
            if s.starts_with("at co-ordinates") { w.buttons.push(button(s, n)?) }
            else if s.starts_with("when the button is clicked") {
                let Some(b) = w.buttons.last_mut() else { return err(n, "no button to attach this to") };
                b.call = ident(field(s, "activate the function", n)?, n)?;
            } else { return err(n, format!("I don't understand '{s}'")) }
        } else if let Some(r) = s.strip_prefix("backend function name:") {
            funcs.push(Func { name: ident(r, n)?, vars: vec![], body: vec![], fail: vec![] });
            failing = false;
        } else {
            let Some(f) = funcs.last_mut() else { return err(n, "name a backend function first") };
            if let Some(r) = s.strip_prefix("variables:") {
                for v in r.split(',').filter(|v| !v.trim().is_empty()) { f.vars.push(ident(v, n)?) }
            } else if s.starts_with("if you have failed") { failing = true }
            else if s.ends_with("one by one:") || s.ends_with("randomly:") {
                let list = if failing { &mut f.fail } else { &mut f.body };
                list.push((n, Action::Choose { random: s.ends_with("randomly:"), options: vec![] }));
                in_block = true;
            }
            else if s.starts_with("when the function is activated") || s.starts_with("once the request is done") {}
            else {
                let a = action(s, n)?;
                let list = if failing { &mut f.fail } else { &mut f.body };
                match list.last_mut() {
                    Some((_, Action::Choose { options, .. })) if in_block => options.push((n, a)),
                    _ => list.push((n, a)),
                }
            }
        }
    }
    if icon_on && icon_path.is_none() { return Err("'app icon enabled: yes' also needs 'app icon: <path to .ico>'".into()) }
    Ok((windows, funcs, dpi, full, background, icon_path.filter(|_| icon_on)))
}

/// Catch mistakes at compile time, not while the user's app is running.
fn check(ws: &[Window], fs: &[Func]) -> R<()> {
    if ws.is_empty() { return Err("no window found".into()) }
    let (mut wn, mut fnames) = (HashSet::new(), HashSet::new());
    for w in ws { if !wn.insert(&w.name) { return Err(format!("window '{}' is created twice", w.name)) } }
    for f in fs { if !fnames.insert(&f.name) { return Err(format!("function '{}' is defined twice", f.name)) } }
    for b in ws.iter().flat_map(|w| &w.buttons) {
        if !fnames.contains(&b.call) { return err(b.line, format!("button calls unknown function '{}'", b.call)) }
    }
    for f in fs {
        let mut vars = HashSet::new();
        for v in &f.vars { if !vars.insert(v.as_str()) { return Err(format!("variable '{v}' is listed twice in '{}'", f.name)) } }
        let mut all = vec![];
        for (failing, x) in f.body.iter().map(|x| (false, x)).chain(f.fail.iter().map(|x| (true, x))) {
            match &x.1 {
                Action::Choose { options, .. } if options.is_empty() => return err(x.0, "list at least one action under this line"),
                Action::Choose { options, .. } => all.extend(options.iter().map(|o| (failing, o))),
                _ => all.push((failing, x)),
            }
        }
        for (failing, (n, a)) in all {
            let known = |v: &str| vars.contains(v) || (failing && v == "cause");
            let used: Vec<&String> = match a {
                Action::Say(p) | Action::Save(p, _) => p.iter().filter_map(|p| if let Part::Var(v) = p { Some(v) } else { None }).collect(),
                Action::Ask(v) => vec![v],
                _ => vec![],
            };
            if let Some(v) = used.iter().find(|v| !known(v)) { return err(*n, format!("unknown variable '{v}'")) }
            if let Action::OpenWindow(w) = a { if !wn.contains(w) { return err(*n, format!("unknown window '{w}'")) } }
        }
    }
    Ok(())
}

/// A safe C string literal (octal escapes, so user text can't break out).
fn c(s: &str) -> String {
    let body: String = s.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b' ' { (b as char).to_string() } else { format!("\\{b:03o}") }).collect();
    format!("\"{body}\"")
}

fn value(p: &Part) -> String {
    match p { Part::Text(t) => c(t), Part::Var(v) if v == "cause" => "cause".into(), Part::Var(v) => format!("v_{v}") }
}

fn emit_action(a: &Action, ws: &[Window], failing: bool) -> String {
    let fail = |why: &str| if failing { "return;".to_string() } else { format!("{{ cause = {why}; goto fail; }}") };
    let join = |p: &[Part]| p.iter().map(|p| format!("ez_add(m, {}); ", value(p))).collect::<String>();
    match a {
        Action::Say(p) => format!("{{ char m[4096] = \"\"; {}ez_say(m); }}", join(p)),
        Action::Ask(v) => format!("if (!ez_ask({}, v_{v})) {}", c(v), fail("\"cancelled\"")),
        Action::Save(p, path) => format!("{{ char m[4096] = \"\"; {}const char *e = ez_save({}, m); if (e) {} }}", join(p), c(path), fail("e")),
        Action::OpenFile(path) => format!("{{ const char *e = ez_show_file({}); if (e) {} }}", c(path), fail("e")),
        Action::OpenLink(url) => format!("if (!ez_open_link({})) {}", c(url), fail("\"could not open the link\"")),
        Action::OpenWindow(w) => format!("ez_page({});", ws.iter().position(|x| &x.name == w).unwrap()),
        Action::Exit => "ez_exit();".into(),
        Action::Background(n) => format!("ez_background({});", colorref(*n)),
        Action::Choose { random, options } => {
            let n = options.len();
            let pick = if *random { format!("switch (ez_random({n}))") } else { format!("static unsigned turn; switch (turn++ % {n})") };
            let cases: String = options.iter().enumerate().map(|(i, (_, a))| format!("case {i}: {{ {} }} break; ", emit_action(a, ws, failing))).collect();
            format!("{{ {pick} {{ {cases}}} }}")
        }
    }
}

/// Windows GUI: the fixed runtime plus the user's functions and windows.
fn emit(ws: &[Window], fs: &[Func], dpi: bool, full: bool, background: u32) -> String {
    let mut o = format!("#include \"ez.h\"\nconst int ez_dpi = {}, ez_full = {};\n", u8::from(dpi), u8::from(full));
    for f in fs { o += &format!("static void f_{}(void);\n", f.name) }
    for f in fs {
        o += &format!("static void f_{}(void) {{\n  const char *cause = \"\";\n", f.name);
        for v in &f.vars { o += &format!("  char v_{v}[1024] = \"\";\n") }
        for (_, a) in &f.body { o += &format!("  {}\n", emit_action(a, ws, false)) }
        o += "  return;\nfail: __attribute__((unused));\n";
        if f.fail.is_empty() { o += "  ez_say(cause);\n" }
        for (_, a) in &f.fail { o += &format!("  {}\n", emit_action(a, ws, true)) }
        o += "  (void)cause;\n}\n\n";
    }
    for (i, w) in ws.iter().enumerate() {
        o += &format!("static const Button buttons_{i}[] = {{\n");
        for b in &w.buttons {
            let n = u32::from_str_radix(&b.colour[1..], 16).unwrap();
            o += &format!("  {{ {}, {}, {}, {}, {}, {}, {}, RGB({}, {}, {}), f_{} }},\n",
                c(&b.label), c(&b.shape.to_lowercase()), b.x, b.y, b.z, b.w, b.h, n >> 16, (n >> 8) & 255, n & 255, b.call);
        }
        o += "  {0}\n};\n";
    }
    o += "const Window windows[] = {\n";
    for (i, w) in ws.iter().enumerate() { o += &format!("  {{ {}, buttons_{i}, {} }},\n", c(&w.name), w.buttons.len()) }
    o + &format!("}};\nconst int window_count = {};\n", ws.len()) + &format!("const COLORREF start_background = {};\n", colorref(background))
}

/// Released copies ship Zig in a "zig" folder next to easy.exe, so users
/// install no C compiler. Without it (when developing Easy), GCC is used.
fn bundled_zig() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    Some(exe.parent()?.join("zig").join(format!("zig{}", env::consts::EXE_SUFFIX))).filter(|z| z.is_file())
}

fn c_compiler() -> Command {
    match bundled_zig() {
        Some(zig) => {
            let mut cmd = Command::new(zig);
            cmd.args(["cc", "-target", "x86_64-windows-gnu", "-fno-sanitize=undefined"]);
            cmd
        }
        None => Command::new("gcc"),
    }
}

fn run_compiler(cmd: &mut Command) -> R<()> {
    let status = cmd.status().map_err(|e| format!("could not run the C compiler: {e}"))?;
    if status.success() { Ok(()) } else { Err("C compiler failed".into()) }
}

/// Compiles runtime.c the first time only, and keeps the result in the temp folder.
/// The folder name changes whenever the runtime or the compiler does.
fn runtime() -> R<(PathBuf, PathBuf)> {
    let (header, code) = (include_str!("ez.h"), include_str!("runtime.c"));
    let mut hash = DefaultHasher::new();
    (header, code, bundled_zig()).hash(&mut hash);
    let dir = env::temp_dir().join(format!("easy-runtime-{:x}", hash.finish()));
    let object = dir.join("runtime.o");
    if !object.is_file() {
        println!("preparing the runtime (first time only)...");
        let io = |e: std::io::Error| e.to_string();
        fs::create_dir_all(&dir).map_err(io)?;
        fs::write(dir.join("ez.h"), header).map_err(io)?;
        fs::write(dir.join("runtime.c"), code).map_err(io)?;
        let partial = dir.join(format!("runtime.{}.o", std::process::id()));
        run_compiler(c_compiler().args(["-O2", "-c"]).arg(dir.join("runtime.c")).arg("-o").arg(&partial))?;
        fs::rename(&partial, &object).map_err(io)?;
    }
    Ok((dir, object))
}

/// Any common image becomes a square .ico holding the sizes Windows asks for.
fn to_ico(data: &[u8]) -> image::ImageResult<Vec<u8>> {
    if data.starts_with(&[0, 0, 1, 0]) { return Ok(data.to_vec()) } // already an icon
    let picture = image::load_from_memory(data)?;
    let mut frames = vec![];
    for size in [16, 32, 48, 64, 128, 256] {
        // keep the shape of the picture: pad with transparency instead of stretching
        let small = picture.resize(size, size, FilterType::Lanczos3).to_rgba8();
        let mut square = image::RgbaImage::new(size, size);
        image::imageops::overlay(&mut square, &small, ((size - small.width()) / 2).into(), ((size - small.height()) / 2).into());
        frames.push(IcoFrame::as_png(square.as_raw(), size, size, image::ExtendedColorType::Rgba8)?);
    }
    let mut ico = vec![];
    IcoEncoder::new(&mut ico).encode_images(&frames)?;
    Ok(ico)
}

/// Turns the picture into something the linker can put inside the program.
/// The path is relative to the folder of the .ez file. The result is kept, so
/// each picture is converted only once.
fn icon_resource(stem: &str, icon: &str) -> R<PathBuf> {
    let path = Path::new(stem).parent().unwrap_or(Path::new("")).join(icon);
    let data = fs::read(&path).map_err(|e| format!("app icon {}: {e}", path.display()))?;
    let mut hash = DefaultHasher::new();
    (&data, bundled_zig()).hash(&mut hash);
    let dir = env::temp_dir().join(format!("easy-icon-{:x}", hash.finish()));
    let out = if bundled_zig().is_some() { "app.res" } else { "app_res.o" };
    let done = dir.join(format!("done-{out}"));
    if done.is_file() { return Ok(done) }
    let ico = to_ico(&data).map_err(|e| format!("app icon {}: {e} (use png, jpg, bmp, gif, webp or ico)", path.display()))?;
    let io = |e: std::io::Error| e.to_string();
    fs::create_dir_all(&dir).map_err(io)?;
    fs::write(dir.join("app.ico"), ico).map_err(io)?;
    fs::write(dir.join("app.rc"), "1 ICON \"app.ico\"\n").map_err(io)?;
    // Both tools run inside the folder, so spaces in the user's paths don't matter.
    let mut tool = match bundled_zig() {
        Some(zig) => { let mut t = Command::new(zig); t.args(["rc", "--", "app.rc", "app.res"]); t }
        None => { let mut t = Command::new("windres"); t.args(["app.rc", "-O", "coff", "-o", "app_res.o"]); t }
    };
    run_compiler(tool.current_dir(&dir))?;
    fs::rename(dir.join(out), &done).map_err(io)?; // only a finished file is reused
    Ok(done)
}

/// Compiles the .ez source into the program at `exe`. Only the user's code is
/// compiled here; `fast` skips optimizing it, for quick reloads.
fn build(src: &str, stem: &str, exe: &str, dll: bool, fast: bool) -> R<()> {
    let (ws, fs_, dpi, full, background, icon) = parse(src)?;
    check(&ws, &fs_)?;
    let c_path = format!("{stem}.c");
    fs::write(&c_path, emit(&ws, &fs_, dpi, full, background)).map_err(|e| e.to_string())?;
    let (include, object) = runtime()?;
    let mut cc = c_compiler();
    if dll { cc.arg("-shared"); }
    cc.arg(if fast { "-O0" } else { "-O2" }).arg("-I").arg(include).arg(&c_path).arg(object).args(["-o", exe]);
    if let Some(icon) = icon.filter(|_| !dll) { cc.arg(icon_resource(stem, &icon)?); }
    if bundled_zig().is_some() { cc.args(["-s", "-Wl,--subsystem,windows"]); } else { cc.arg("-mwindows"); }
    run_compiler(cc.args(["-lgdi32", "-luser32", "-lshell32"]))
}

fn stop(app: &mut Option<Child>) {
    if let Some(mut child) = app.take() { let _ = child.kill(); let _ = child.wait(); }
}

/// Hot reload: new buttons and code go into the running window as a DLL.
/// Only a settings change (or a closed app) needs a fresh start.
fn watch(path: &str, stem: &str, exe: &str) -> R<()> {
    // All temporary reload files live in one folder, erased when the app closes.
    let temp = format!("{stem}.ezlive");
    let note = format!("{temp}/reload");
    let state = format!("{temp}/state");
    let _ = fs::remove_dir_all(&temp); // left over from an earlier run
    let (mut last, mut app, mut running) = (String::new(), None::<Child>, (false, false, None));
    let mut version = 0;
    println!("watching {path} (Ctrl+C to stop)");
    loop {
        if app.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(Some(_)))) {
            app = None;
            let _ = fs::remove_dir_all(&temp);
            println!("app closed, temporary files erased");
        }
        if let Ok(src) = fs::read_to_string(path) {
            if !src.is_empty() && src != last {
                let timer = Instant::now();
                let result = parse(&src).and_then(|p| {
                    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
                    let settings = (p.2, p.3, p.5);
                    let alive = app.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                    if alive && settings == running {
                        version += 1;
                        let dll = format!("{temp}/{version}.dll");
                        build(&src, stem, &dll, true, true)?;
                        let full_path = env::current_dir().map_err(|e| e.to_string())?.join(&dll);
                        fs::write(&note, full_path.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR).as_bytes()).map_err(|e| e.to_string())?;
                        println!("updated in {} ms", timer.elapsed().as_millis());
                    } else {
                        let new = format!("{stem}.new{}", env::consts::EXE_SUFFIX);
                        build(&src, stem, &new, false, true)?;
                        stop(&mut app);
                        let _ = fs::remove_file(&note);
                        fs::rename(&new, exe).map_err(|e| format!("could not replace {exe}: {e} (is it still open?)"))?;
                        app = Some(Command::new(exe).env("EZ_STATE", &state).env("EZ_RELOAD", &note).spawn().map_err(|e| format!("could not start {exe}: {e}"))?);
                        running = settings;
                        println!("started in {} ms", timer.elapsed().as_millis());
                    }
                    Ok(())
                });
                if let Err(e) = result { eprintln!("easy error: {e}") }
                last = src;
            }
        }
        thread::sleep(Duration::from_millis(30));
    }
}

fn run() -> R<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(path) = args.iter().find(|p| p.ends_with(".ez")) else { return Err("usage: easy <file.ez> [--build | --watch]".into()) };
    let stem = path.trim_end_matches(".ez");
    let exe = env::current_dir().map_err(|e| e.to_string())?.join(format!("{stem}{}", env::consts::EXE_SUFFIX));
    let exe = exe.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR);
    if args.iter().any(|a| a == "--watch") { return watch(path, stem, &exe) }
    let src = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let timer = Instant::now();
    build(&src, stem, &exe, false, false)?;
    if args.iter().any(|a| a == "--build") {
        println!("built {exe} in {} ms", timer.elapsed().as_millis());
    } else {
        Command::new(&exe).spawn().map_err(|e| format!("could not start {exe}: {e}"))?;
    }
    Ok(())
}

fn main() { if let Err(e) = run() { eprintln!("easy error: {e}"); exit(1) } }