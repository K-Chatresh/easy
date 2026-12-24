//! easy: compiles Easy (.ez) to C, then to a native binary with the C optimizer.
use std::{collections::HashSet, env, fs, process::{exit, Child, Command}, thread, time::Duration};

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

fn parse(src: &str) -> R<(Vec<Window>, Vec<Func>, bool, bool, u32)> {
    let (mut windows, mut funcs): (Vec<Window>, Vec<Func>) = (vec![], vec![]);
    let (mut backend, mut failing, mut dpi, mut full) = (false, false, false, false);
    let mut background = 0xFFFFFF;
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
    Ok((windows, funcs, dpi, full, background))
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
    let join = |p: &[Part]| p.iter().map(|p| format!("add(m, {}); ", value(p))).collect::<String>();
    match a {
        Action::Say(p) => format!("{{ char m[4096] = \"\"; {}say(m); }}", join(p)),
        Action::Ask(v) => format!("if (!ask({}, v_{v})) {}", c(v), fail("\"cancelled\"")),
        Action::Save(p, path) => format!("{{ char m[4096] = \"\"; {}FILE *f = fopen({}, \"a\"); if (!f) {} fprintf(f, \"%s\\n\", m); if (fclose(f)) {} }}", join(p), c(path), fail("strerror(errno)"), fail("strerror(errno)")),
        Action::OpenFile(path) => format!("{{ char m[4096] = \"\"; FILE *f = fopen({}, \"r\"); if (!f) {} m[fread(m, 1, 4095, f)] = 0; fclose(f); say(m); }}", c(path), fail("strerror(errno)")),
        Action::OpenLink(url) => format!("if ((INT_PTR)ShellExecuteA(0, \"open\", {}, 0, 0, SW_SHOWNORMAL) <= 32) {}", c(url), fail("\"could not open the link\"")),
        Action::OpenWindow(w) => format!("PostMessageA(app, WM_APP + 1, {}, 0);", ws.iter().position(|x| &x.name == w).unwrap()),
        Action::Exit => "exit(0);".into(),
        Action::Choose { random, options } => {
            let pick = if *random { "static int seeded; if (!seeded) { srand(GetTickCount()); seeded = 1; } switch (rand()" } else { "static unsigned turn; switch (turn++" };
            let cases: String = options.iter().enumerate().map(|(i, (_, a))| format!("case {i}: {{ {} }} break; ", emit_action(a, ws, failing))).collect();
            format!("{{ {pick} % {}) {{ {cases}}} }}", options.len())
        }
        Action::Background(n) => format!("SendMessageA(app, WM_APP + 2, {}, 0);", colorref(*n)),
    }
}

/// Windows GUI: the fixed runtime plus the user's functions and windows.
fn emit(ws: &[Window], fs: &[Func], dpi: bool, full: bool, background: u32) -> String {
    let mut o = format!("#define EZ_DPI {}\n#define EZ_FULL {}\n{}", u8::from(dpi), u8::from(full), include_str!("runtime.c"));
    for f in fs { o += &format!("static void f_{}(void);\n", f.name) }
    for f in fs {
        o += &format!("static void f_{}(void) {{\n  const char *cause = \"\";\n", f.name);
        for v in &f.vars { o += &format!("  char v_{v}[1024] = \"\";\n") }
        for (_, a) in &f.body { o += &format!("  {}\n", emit_action(a, ws, false)) }
        o += "  return;\nfail: __attribute__((unused));\n";
        if f.fail.is_empty() { o += "  say(cause);\n" }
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

/// Compiles the .ez source into the program at `exe`.
fn build(src: &str, stem: &str, exe: &str, dll: bool) -> R<()> {
    let (ws, fs_, dpi, full, background) = parse(src)?;
    check(&ws, &fs_)?;
    let c_path = format!("{stem}.c");
    fs::write(&c_path, emit(&ws, &fs_, dpi, full, background)).map_err(|e| e.to_string())?;
    let mut gcc = Command::new("gcc");
    if dll { gcc.arg("-shared"); }
    let status = gcc.args(["-O2", &c_path, "-o", exe, "-mwindows", "-lgdi32", "-luser32", "-lshell32"]).status().map_err(|e| format!("could not run gcc: {e}"))?;
    if !status.success() { return Err("C compiler failed".into()) }
    Ok(())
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
    let (mut last, mut app, mut running) = (String::new(), None::<Child>, (false, false));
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
                let result = parse(&src).and_then(|p| {
                    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
                    let settings = (p.2, p.3);
                    let alive = app.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                    if alive && settings == running {
                        version += 1;
                        let dll = format!("{temp}/{version}.dll");
                        build(&src, stem, &dll, true)?;
                        let full_path = env::current_dir().map_err(|e| e.to_string())?.join(&dll);
                        fs::write(&note, full_path.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR).as_bytes()).map_err(|e| e.to_string())?;
                        println!("updated");
                    } else {
                        let new = format!("{stem}.new{}", env::consts::EXE_SUFFIX);
                        build(&src, stem, &new, false)?;
                        stop(&mut app);
                        let _ = fs::remove_file(&note);
                        fs::rename(&new, exe).map_err(|e| format!("could not replace {exe}: {e} (is it still open?)"))?;
                        app = Some(Command::new(exe).env("EZ_STATE", &state).env("EZ_RELOAD", &note).spawn().map_err(|e| format!("could not start {exe}: {e}"))?);
                        running = settings;
                        println!("started");
                    }
                    Ok(())
                });
                if let Err(e) = result { eprintln!("easy error: {e}") }
                last = src;
            }
        }
        thread::sleep(Duration::from_millis(300));
    }
}

fn run() -> R<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(path) = args.iter().find(|p| p.ends_with(".ez")) else { return Err("usage: easy <file.ez> [--watch]".into()) };
    let stem = path.trim_end_matches(".ez");
    let exe = format!("{stem}{}", env::consts::EXE_SUFFIX);
    if args.iter().any(|a| a == "--watch") { return watch(path, stem, &exe) }
    let src = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    build(&src, stem, &exe, false)?;
    println!("built {exe}");
    Ok(())
}

fn main() { if let Err(e) = run() { eprintln!("easy error: {e}"); exit(1) } }