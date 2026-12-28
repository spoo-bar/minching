//! The tests share the desktop and its keyboard focus, so run them with `--test-threads=1`.

#![cfg(windows)]

mod screen;
mod session;
mod theme;

use screen::{Area, Color, Shot, parse_color, saturation};
use session::{Folders, PATIENCE, Session};
use std::fs;
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use theme::UserTheme;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongPtrW, HTMAXBUTTON, IsIconic, IsWindowVisible, IsZoomed, SW_MINIMIZE,
    ShowWindow, WS_MAXIMIZEBOX, WS_THICKFRAME,
};

const SECOND: Duration = Duration::from_secs(1);

const PARAGRAPH: &str = "Morning pages. The rain stopped before seven, and the street smelled of \
    wet stone. I want to keep this habit for a month before I judge it.";

#[test]
fn typing_is_saved_as_utf8_within_a_second() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    let text = "Grüße aus Zürich 🎉\nund ein €";
    session.type_text(text);
    folders.expect_note(text, SECOND);

    let files = fs::read_dir(folders.notes()).unwrap();
    let names = Vec::from_iter(files.map(|file| file.unwrap().file_name()));
    assert_eq!(names, ["Note.md"], "saving left other files behind");
}

#[test]
fn a_note_without_text_creates_no_file() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    session.press(&[VK_BACK]);
    session.press(&[VK_LEFT]);
    session.close();
    let files = fs::read_dir(folders.notes()).map_or(0, |files| files.count());
    assert_eq!(files, 0, "a file appeared although nothing was typed");
}

#[test]
fn the_editing_keys_change_the_note() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    session.type_text("one two three");
    folders.expect_note("one two three", PATIENCE);
    session.press(&[VK_CONTROL, VK_SHIFT, VK_LEFT]);
    session.press(&[VK_CONTROL, VK_X]);
    folders.expect_note("one two ", PATIENCE);
    session.press(&[VK_HOME]);
    session.press(&[VK_CONTROL, VK_V]);
    folders.expect_note("threeone two ", PATIENCE);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_note("one two ", PATIENCE);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_note("one two three", PATIENCE);
    session.press(&[VK_CONTROL, VK_Y]);
    session.press(&[VK_CONTROL, VK_SHIFT, VK_Z]);
    folders.expect_note("threeone two ", PATIENCE);
    session.press(&[VK_CONTROL, VK_BACK]);
    session.press(&[VK_DELETE]);
    session.press(&[VK_CONTROL, VK_A]);
    session.press(&[VK_CONTROL, VK_C]);
    session.press(&[VK_CONTROL, VK_END]);
    session.press(&[VK_RETURN]);
    session.press(&[VK_CONTROL, VK_V]);
    folders.expect_note("ne two \nne two ", PATIENCE);
}

#[test]
fn a_double_click_selects_a_word() {
    let folders = Folders::with_note("one two three");
    let session = Session::launch(&folders);
    let (left, top) = column(session.client_width());
    session.double_click(left + 52.0, top + 15.0);
    session.type_text("2");
    folders.expect_note("one 2 three", PATIENCE);
}

#[test]
fn a_click_ticks_a_checkbox_and_leaves_the_caret_alone() {
    let folders = Folders::with_note("# List\n- [ ] milk\n[ ] eggs");
    let session = Session::launch(&folders);
    let (left, top) = column(session.client_width());
    let second_box = top + (38.0 + 14.0) + (30.0 + 6.0) + 15.0;
    session.click(left + 9.0, second_box);
    folders.expect_note("# List\n- [ ] milk\n[x] eggs", PATIENCE);
    session.type_text("!");
    folders.expect_note("# List\n- [ ] milk\n[x] eggs!", PATIENCE);
    session.click(left + 2.0, second_box + 6.0);
    folders.expect_note("# List\n- [ ] milk\n[ ] eggs!", PATIENCE);
}

#[test]
fn the_keys_move_through_styled_lines() {
    let folders = Folders::with_note("# Title\n\n- [ ] milk\ntea");
    let session = Session::launch(&folders);
    session.press(&[VK_HOME]);
    for _ in 0..3 {
        session.press(&[VK_UP]);
    }
    session.type_text("A ");
    folders.expect_note("# A Title\n\n- [ ] milk\ntea", PATIENCE);
    session.press(&[VK_HOME]);
    session.type_text("#");
    folders.expect_note("## A Title\n\n- [ ] milk\ntea", PATIENCE);
    session.press(&[VK_DOWN]);
    session.press(&[VK_DOWN]);
    session.press(&[VK_END]);
    session.press(&[VK_CONTROL, VK_LEFT]);
    session.press(&[VK_BACK]);
    folders.expect_file("A Title.md", "## A Title\n\nmilk\ntea", PATIENCE);
}

#[test]
fn the_title_names_the_file_and_its_links_follow() {
    let folders = folder_with(&[
        ("Plan.md", "Buy [[shopping]]"),
        ("Note.md", "# Shopping\nmilk"),
    ]);
    let session = Session::launch(&folders);
    session.press(&[VK_CONTROL, VK_HOME]);
    session.press(&[VK_END]);
    session.type_text(" list");
    folders.expect_note("# Shopping list\nmilk", PATIENCE);
    session.press(&[VK_DOWN]);
    folders.expect_file("Shopping list.md", "# Shopping list\nmilk", PATIENCE);
    folders.expect_file("Plan.md", "Buy [[Shopping list]]", PATIENCE);
    assert!(!folders.note().exists(), "the old file is still there");
    session.close();

    // Plan.md changed later, and still this is the note that opens.
    let session = Session::launch(&folders);
    session.type_text("!");
    folders.expect_file("Shopping list.md", "# Shopping list\nmilk!", PATIENCE);
}

#[test]
fn closing_names_the_file_too() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    session.type_text("# Todo: today");
    session.close();
    folders.expect_file("Todo today.md", "# Todo: today", Duration::ZERO);
    let session = Session::launch(&folders);
    session.type_text("!");
    folders.expect_file("Todo today.md", "# Todo: today!", PATIENCE);
    session.close();
    folders.expect_file("Todo today!.md", "# Todo: today!", Duration::ZERO);
}

fn folder_with(notes: &[(&str, &str)]) -> Folders {
    let folders = Folders::new();
    fs::create_dir(folders.notes()).unwrap();
    for (name, text) in notes {
        fs::write(folders.notes().join(name), text).unwrap();
        // The last one is the newest, so it opens first.
        thread::sleep(Duration::from_millis(20));
    }
    folders
}

fn open_search(session: &Session, query: &str) {
    session.press(&[VK_CONTROL, VK_K]);
    session.type_text(query);
}

#[test]
fn search_opens_a_note_by_its_text() {
    let folders = folder_with(&[("Bread.md", "# Bread\nRye FLOUR"), ("Tea.md", "# Tea")]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    session.type_text("!");
    open_search(&session, "flour");
    session.press(&[VK_RETURN]);
    session.type_text(">");
    folders.expect_file("Bread.md", "># Bread\nRye FLOUR", PATIENCE);
    folders.expect_file("Tea!.md", "# Tea!", PATIENCE);
}

#[test]
fn escape_returns_to_the_same_place() {
    let folders = Folders::with_note("one two");
    let session = Session::launch(&folders);
    session.expect_line("library 1");
    session.press(&[VK_CONTROL, VK_LEFT]);
    open_search(&session, "anything");
    session.press(&[VK_ESCAPE]);
    session.type_text("and ");
    folders.expect_note("one and two", PATIENCE);
    // What was just typed is found too, and Enter then goes back to it.
    open_search(&session, "one and");
    session.press(&[VK_RETURN]);
    session.type_text("a half ");
    folders.expect_note("one and a half two", PATIENCE);
}

#[test]
fn search_creates_a_note() {
    let folders = Folders::with_note("one");
    let session = Session::launch(&folders);
    session.expect_line("library 1");
    open_search(&session, "Ideas: new");
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.type_text("first");
    folders.expect_file("Ideas new.md", "# Ideas: new\nfirst", PATIENCE);
    // A note with this title exists now, so Ctrl+Enter opens it.
    open_search(&session, "NOTE");
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.type_text("zero ");
    folders.expect_note("zero one", PATIENCE);
    open_search(&session, "ideas: new");
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.press(&[VK_CONTROL, VK_END]);
    session.type_text("!");
    folders.expect_file("Ideas new.md", "# Ideas: new\nfirst!", PATIENCE);
    let files = fs::read_dir(folders.notes()).unwrap().count();
    assert_eq!(files, 2);
}

#[test]
fn a_hashtag_leads_to_the_other_notes_that_have_it() {
    let folders = folder_with(&[
        ("Bread.md", "# Bread\nfrom the #Küche"),
        ("Bike.md", "# Bike\nküche"),
        ("Tea.md", "#küche"),
    ]);
    let session = Session::launch(&folders);
    session.expect_line("library 3");
    // The caret is at the end of the hashtag. The first row is this note and the next one Bread.
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.press(&[VK_DOWN]);
    session.press(&[VK_RETURN]);
    session.type_text(">");
    folders.expect_file("Bread.md", "># Bread\nfrom the #Küche", PATIENCE);

    open_search(&session, "tea");
    session.press(&[VK_RETURN]);
    session.wait_until_idle();
    let (left, top) = column(session.client_width());
    session.control_click(left + 30.0, top + 15.0);
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.type_text("soup");
    folders.expect_file("New note.md", "#küche soup", PATIENCE);
}

#[test]
fn a_link_leads_to_its_note_and_alt_left_back() {
    let tea = "see [[bread]] and [[Soup: hot]]";
    let folders = folder_with(&[("Bread.md", "# Bread"), ("Tea.md", tea)]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    session.press(&[VK_HOME]);
    for _ in 0..5 {
        session.press(&[VK_RIGHT]);
    }
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.type_text(">");
    folders.expect_file("Bread.md", "># Bread", PATIENCE);

    // The caret is where it was, and the first key after Alt is not lost.
    session.press(&[VK_MENU, VK_LEFT]);
    session.type_text("!");
    folders.expect_file("Tea.md", &tea.replace("[[bread", "[![bread"), PATIENCE);
    session.press(&[VK_BACK]);

    // This note does not exist yet, so following the link creates it.
    session.press(&[VK_END]);
    session.press(&[VK_CONTROL, VK_RETURN]);
    session.type_text("x");
    folders.expect_file("Soup hot.md", "# Soup: hot\nx", PATIENCE);
    session.press(&[VK_MENU, VK_LEFT]);
    session.type_text(".");
    folders.expect_file("Tea.md", &format!("{tea}."), PATIENCE);
}

#[test]
fn a_file_from_elsewhere_opens_and_saves_in_place() {
    let folders = folder_with(&[("Plan.md", "plan"), ("Note.md", "one")]);
    let elsewhere = folders.notes().parent().unwrap().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let (read_me, other) = (elsewhere.join("Read me.md"), elsewhere.join("other.md"));
    fs::write(&read_me, "# Read me\nfirst").unwrap();
    fs::write(&other, "other").unwrap();
    let expect = |path: &Path, text: &str| {
        let name = Path::new("..")
            .join("elsewhere")
            .join(path.file_name().unwrap());
        folders.expect_file(name.to_str().unwrap(), text, PATIENCE);
    };

    // Started with a file, as by a double click. Its title does not name it.
    let session = Session::launch_with(&folders, &read_me);
    session.expect_line("library 2");
    session.press(&[VK_END]);
    session.type_text("!");
    session.press(&[VK_DOWN]);
    expect(&read_me, "# Read me!\nfirst");

    // Started again while it runs, it opens the file in a new window, which gets the keys.
    session.open(&folders, &other);
    session.type_text(">");
    expect(&other, ">other");

    // The search still shows the notes folder, and from there Alt+Left leads back.
    open_search(&session, "plan");
    session.press(&[VK_RETURN]);
    session.type_text(">");
    folders.expect_file("Plan.md", ">plan", PATIENCE);
    session.press(&[VK_MENU, VK_LEFT]);
    session.type_text("an");
    expect(&other, ">another");

    // A note in the folder is a note, however its path is written.
    let note = elsewhere.join("..").join("notes").join("note.MD");
    session.open(&folders, &note);
    session.type_text("# ");
    session.quit();
    folders.expect_file("one.md", "# one", Duration::ZERO);
    let session = Session::launch(&folders);
    session.type_text("!");
    folders.expect_file("one.md", "# one!", PATIENCE);
    let files = fs::read_dir(&elsewhere).unwrap().count();
    assert_eq!(files, 2);
}

#[test]
fn a_file_opens_in_a_window_of_its_own() {
    let folders = folder_with(&[("a.md", "a"), ("b.md", "b")]);
    let (a, b) = (folders.notes().join("a.md"), folders.notes().join("b.md"));
    let session = Session::launch_with(&folders, &a);
    session.wait_until_idle();
    let newest = |session: &Session| session.latest("window ");
    let first = newest(&session);
    session.open(&folders, &b);
    let second = newest(&session);
    assert_ne!(first, second, "no new window opened");
    let window = session::handle(&second);
    session.expect_visible(session.window, true);
    session.expect_visible(window, true);
    session.type_text("1");
    folders.expect_file("b.md", "1b", PATIENCE);
    folders.expect_file("a.md", "a", Duration::ZERO);

    // A note that is open already comes to the front in its own window.
    session.open(&folders, &a);
    assert!(session.is_in_front());
    session.type_text("2");
    folders.expect_file("a.md", "2a", PATIENCE);
    open_search(&session, "b");
    session.press(&[VK_RETURN]);
    session.wait_until_idle();
    assert!(!session.is_in_front());
    session.type_text("3");
    folders.expect_file("b.md", "13b", PATIENCE);
    assert_eq!(newest(&session), second, "a note is open twice");

    // Closing the new window leaves the first one alone.
    session.ask_to_close();
    session.expect_visible(window, false);
    session.wait_until_idle();
    session.expect_visible(session.window, true);

    // A closed main window has nothing to keep, so it shows the next file itself.
    session.click(400.0, 300.0);
    session.ask_to_close();
    session.expect_visible(session.window, false);
    session.open(&folders, &b);
    assert_eq!(newest(&session), second);
    assert!(session.is_in_front());
    session.type_text("4");
    folders.expect_file("b.md", "413b", PATIENCE);
    session.close();
}

#[test]
fn the_jump_list_has_five_recent_notes() {
    let names = ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md"];
    let folders = folder_with(&names.map(|name| (name, "text")));
    let session = Session::launch(&folders);
    let mut newest = names.map(|name| name.trim_end_matches(".md"));
    newest.reverse();
    assert_eq!(session.expect_line("jump "), newest[..5].join("|"));

    // A changed note moves to the top.
    thread::sleep(Duration::from_millis(20));
    fs::write(folders.notes().join("a.md"), "changed").unwrap();
    assert_eq!(session.expect_line("jump "), "a|f|e|d|c");
    session.close();
}

#[test]
fn the_tasks_of_the_jump_list_work_in_a_running_minchu() {
    let folders = Folders::with_note("one");
    let session = Session::launch(&folders);
    let start = |task: &str| {
        let mut second = session::command(&folders).arg(task).spawn().unwrap();
        assert!(second.wait().unwrap().success());
    };
    session.ask_to_close();
    session.expect_visible(session.window, false);

    start("--quick");
    session.expect_visible(session.quick, true);
    assert!(!unsafe { IsWindowVisible(session.window) }.as_bool());
    session.wait_until_idle();
    session.press(&[VK_ESCAPE]);
    session.expect_visible(session.quick, false);

    start("--today");
    session.expect_visible(session.window, true);
    session.wait_until_idle();
    session.type_text("Milk");
    session.close();
    assert_eq!(day_notes(&folders), 1);
    folders.expect_note("one", Duration::ZERO);
}

#[test]
fn the_tasks_of_the_jump_list_start_minchu() {
    let folders = Folders::with_note("one");
    let session = Session::launch_with(&folders, "--today");
    session.type_text("Milk");
    session.close();
    assert_eq!(day_notes(&folders), 1);

    let session = Session::launch_quick_note(&folders);
    assert!(!unsafe { IsWindowVisible(session.window) }.as_bool());
    session.quit();
}

/// How many notes are named after a day.
fn day_notes(folders: &Folders) -> usize {
    let files = fs::read_dir(folders.notes()).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    names
        .filter(|name| name.starts_with("20") && name.len() == 13)
        .count()
}

#[test]
fn a_quick_note_opens_while_the_window_is_closed() {
    let folders = Folders::with_note("one");
    let session = Session::launch(&folders);
    session.ask_to_close();
    session.expect_visible(session.window, false);

    // Closed again without a word, it leaves no file.
    session.open_quick_note();
    session.press(&[VK_ESCAPE]);
    session.expect_visible(session.quick, false);

    session.open_quick_note();
    session.type_text("Ask Jonas: shelf brackets\nand the drill");
    session.press(&[VK_ESCAPE]);
    session.expect_visible(session.quick, false);
    let text = "Ask Jonas: shelf brackets\nand the drill";
    folders.expect_file("Ask Jonas shelf brackets.md", text, PATIENCE);

    // The next one is empty again, and Ctrl+O goes on with it in the big window.
    session.open_quick_note();
    session.type_text("Tea");
    session.press(&[VK_CONTROL, VK_O]);
    session.expect_visible(session.window, true);
    session.expect_visible(session.quick, false);
    session.wait_until_idle();
    session.type_text(" and cake");
    folders.expect_file("Tea.md", "Tea and cake", PATIENCE);
    let files = fs::read_dir(folders.notes()).unwrap().count();
    assert_eq!(files, 3);
    session.close();
}

#[test]
fn minchu_starts_in_the_tray_without_a_window() {
    let folders = Folders::with_note("one");
    let session = Session::launch_in_tray(&folders);
    assert!(!unsafe { IsWindowVisible(session.window) }.as_bool());
    session.open_quick_note();
    session.type_text("two");
    session.press(&[VK_ESCAPE]);
    session.expect_visible(session.quick, false);
    folders.expect_file("two.md", "two", PATIENCE);
    fs::remove_file(folders.notes().join("two.md")).unwrap();

    // The note may change before its window opens for the first time.
    fs::write(folders.note(), "one, changed").unwrap();
    let mut second = session::command(&folders).spawn().unwrap();
    assert!(second.wait().unwrap().success());
    session.expect_visible(session.window, true);
    session.wait_until_idle();
    session.type_text("!");
    folders.expect_note("one, changed!", PATIENCE);
    session.quit();
}

#[test]
fn a_day_gets_a_file_only_once_something_is_typed() {
    let folders = folder_with(&[("Plan.md", "plan")]);
    let session = Session::launch(&folders);
    session.press(&[VK_CONTROL, VK_D]);
    Shot::take(&session, "today");
    session.press(&[VK_LEFT]);
    session.close();
    let names = || -> Vec<_> {
        let files = fs::read_dir(folders.notes()).unwrap();
        files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    assert_eq!(names(), ["Plan.md"], "an untouched day left a file");

    let session = Session::launch(&folders);
    session.press(&[VK_CONTROL, VK_D]);
    session.type_text("Jonas rang\n");
    // Ctrl+D goes on with the same day.
    open_search(&session, "plan");
    session.press(&[VK_CONTROL, VK_D]);
    session.type_text("twice");
    session.close();
    let names = names();
    let day = names.iter().find(|name| *name != "Plan.md").unwrap();
    let digits = day.bytes().filter(u8::is_ascii_digit).count();
    assert!(day.len() == 13 && digits == 8, "today is called {day}");
    let text = fs::read_to_string(folders.notes().join(day)).unwrap();
    let (title, rest) = text.split_once('\n').unwrap();
    // Such as # Monday, 28 December.
    let (weekday, date) = title.split_once(", ").unwrap();
    let has_day = date.contains(|char: char| char.is_ascii_digit());
    let has_month = date.contains(char::is_alphabetic);
    assert!(
        weekday.starts_with("# ") && weekday.len() > 4 && has_day && has_month,
        "the title is {title:?}"
    );
    assert_eq!(rest, "Jonas rang\ntwice");
}

#[test]
fn alt_with_up_and_down_moves_between_days_that_have_a_note() {
    let folders = folder_with(&[
        ("2020-01-01.md", "# First"),
        ("2020-01-05.md", "# Second"),
        ("Plan.md", "plan"),
    ]);
    let session = Session::launch(&folders);
    session.expect_line("library 3");
    session.press(&[VK_MENU, VK_UP]);
    session.type_text("1");
    folders.expect_file("Plan.md", "plan1", PATIENCE);
    session.press(&[VK_CONTROL, VK_D]);
    session.press(&[VK_MENU, VK_UP]);
    session.press(&[VK_MENU, VK_UP]);
    session.press(&[VK_MENU, VK_UP]);
    session.type_text("1");
    folders.expect_file("2020-01-01.md", "1# First", PATIENCE);
    session.press(&[VK_MENU, VK_DOWN]);
    session.press(&[VK_MENU, VK_DOWN]);
    session.type_text("2");
    folders.expect_file("2020-01-05.md", "2# Second", PATIENCE);
}

#[test]
fn tab_completes_hashtags_and_links() {
    let folders = folder_with(&[
        ("Flat.md", "# Flat meeting\n#baking"),
        ("Flour.md", "# Flour\n#baking #balcony"),
        ("Note.md", ""),
    ]);
    let session = Session::launch(&folders);
    session.expect_line("library 3");
    session.type_text("#ba");
    let shot = Shot::take(&session, "suggestion");
    check_only_text(&session, &shot);
    let footer = Area {
        top: shot.size().1 - 44.0,
        ..shot.inside()
    };
    let page = page_color(&session);
    let ink = shot.pixels(&footer).filter(|pixel| pixel.2 != page).count();
    assert!(ink > 20, "the keys are not explained");
    session.press(&[VK_TAB]);
    folders.expect_note("#baking", PATIENCE);

    // The most used hashtag comes first, and Down shows the next one.
    session.type_text(" #b");
    session.press(&[VK_DOWN]);
    session.press(&[VK_TAB]);
    session.type_text(" [[FL");
    session.press(&[VK_TAB]);
    folders.expect_note("#baking #balcony [[Flour]]", PATIENCE);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_note("#baking #balcony [[FL", PATIENCE);

    // Without a suggestion these keys do what they always did.
    session.press(&[VK_ESCAPE]);
    session.press(&[VK_TAB]);
    session.type_text("\nx");
    session.press(&[VK_UP]);
    session.press(&[VK_DOWN]);
    session.type_text("y");
    folders.expect_note("#baking #balcony [[FL\t\nxy", PATIENCE);
}

#[test]
fn a_link_is_dotted_until_its_note_exists() {
    let folders = folder_with(&[
        ("mmmmmmmm.md", ""),
        ("Tea.md", "[[mmmmmmmm]]\n[[wwwwwwww]]\n"),
    ]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    let hint = match session.latest("mode ").as_str() {
        "dark" => [0xCC, 0xCC, 0xCC],
        _ => [0x5C, 0x5C, 0x5C],
    };
    let underline = |shot: &Shot, line: f32| {
        let (left, top) = column(shot.size().0);
        // Between the brackets, which reach below the letters.
        let area = Area {
            left: left + 20.0,
            top: top + line * 30.0 + 24.0,
            right: left + 80.0,
            bottom: top + line * 30.0 + 29.0,
        };
        shot.count(&area, hint)
    };
    let shot = Shot::take(&session, "links");
    let (solid, dotted) = (underline(&shot, 0.0), underline(&shot, 1.0));
    assert!(dotted > 5, "the missing note's link has no line: {dotted}");
    assert!(solid > 2 * dotted, "{solid} against {dotted} pixels");

    fs::write(folders.notes().join("wwwwwwww.md"), "").unwrap();
    session.expect_line("library 3");
    let shot = Shot::take(&session, "links-exist");
    assert_eq!(underline(&shot, 1.0), solid, "the link is still dotted");
}

#[test]
fn hashtags_can_be_browsed() {
    let folders = folder_with(&[("A.md", "#one #two"), ("B.md", "#two\n```\n#code\n```")]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    open_search(&session, "#");
    session.expect_line("library 2");
    Shot::take(&session, "hashtags");
    session.press(&[VK_RETURN]);
    // Now the query is #one, which only A has.
    session.press(&[VK_RETURN]);
    session.type_text(">");
    folders.expect_file("A.md", ">#one #two", PATIENCE);
}

#[test]
fn hashtags_are_underlined_and_code_is_plain() {
    let folders = Folders::with_note("mm #mmmm\n```\n# mmmm\n#mmmm **mm**\n```\n");
    let session = Session::launch(&folders);
    let shot = Shot::take(&session, "hashtag");
    let (left, top) = column(shot.size().0);
    let hint = match session.latest("mode ").as_str() {
        "dark" => [0xCC, 0xCC, 0xCC],
        _ => [0x5C, 0x5C, 0x5C],
    };
    let line = |number: f32| Area {
        left: left - 40.0,
        top: top + number * 30.0,
        right: left + 620.0,
        bottom: top + (number + 1.0) * 30.0,
    };
    // Below the letters, where only the underline can be.
    let under = Area {
        top: top + 24.0,
        bottom: top + 29.0,
        ..line(0.0)
    };
    assert!(
        shot.count(&under, hint) > 30,
        "the hashtag is not underlined"
    );
    for number in 1..5 {
        let dimmed = shot.count(&line(number as f32), hint);
        assert_eq!(dimmed, 0, "line {number} is code and looks like Markdown");
    }
    // Without the end of the block, the line after it is code as well.
    session.press(&[VK_BACK]);
    session.press(&[VK_BACK]);
    session.type_text("\n# mm");
    let shot = Shot::take(&session, "open-code");
    assert_eq!(
        shot.count(&line(5.0), hint),
        0,
        "an open block does not go on"
    );
}

#[test]
fn undo_works_after_another_note_was_open() {
    let folders = folder_with(&[("B.md", "b"), ("A.md", "a")]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    session.type_text("1");
    open_search(&session, "B");
    session.press(&[VK_RETURN]);
    session.type_text("2");
    folders.expect_file("B.md", "2b", PATIENCE);
    // Another program changes the first note while it is not open.
    fs::write(folders.notes().join("A.md"), "a1!").unwrap();
    open_search(&session, "A");
    session.press(&[VK_RETURN]);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_file("A.md", "a1", PATIENCE);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_file("A.md", "a", PATIENCE);
}

#[test]
fn a_deleted_note_is_in_the_recycle_bin() {
    let folders = folder_with(&[("B.md", "b"), ("A.md", "a")]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    session.type_text(" new");
    open_search(&session, "delete");
    Shot::take(&session, "delete");
    session.press(&[VK_RETURN]);
    session::expect_gone(&folders.notes().join("A.md"));
    // Windows may drop keys that are pressed while it moves the file.
    session.wait_until_idle();
    session.type_text("next ");
    folders.expect_file("B.md", "next b", PATIENCE);
    let recycled = recycled(&folders.notes().join("A.md"));
    assert_eq!(recycled.as_deref(), Some("a new"));

    open_search(&session, "a new");
    session.press(&[VK_CONTROL, VK_RETURN]);
    folders.expect_file("a new.md", "# a new\n", PATIENCE);
}

/// Finds what was deleted from `path`, and removes it from the Recycle Bin.
fn recycled(path: &Path) -> Option<String> {
    // The folder of a test has a name of its own, but Windows may spell those above it
    // differently.
    let mut parts: Vec<_> = path.iter().rev().take(3).collect();
    parts.reverse();
    let ending = PathBuf::from_iter(parts);
    let ending: Vec<u8> = ending
        .to_str()?
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    // Each user has a folder there. $I files say where a file was, and $R files are the files.
    let drive = path.ancestors().last()?;
    for user in fs::read_dir(drive.join("$Recycle.Bin")).ok()?.flatten() {
        for file in fs::read_dir(user.path()).into_iter().flatten().flatten() {
            let name = file.file_name().into_string().unwrap_or_default();
            let Some(rest) = name.strip_prefix("$I") else {
                continue;
            };
            let origin = fs::read(file.path()).unwrap_or_default();
            if origin.windows(ending.len()).any(|part| part == ending) {
                let deleted = file.path().with_file_name(format!("$R{rest}"));
                let text = fs::read_to_string(&deleted).ok();
                let _ = fs::remove_file(deleted);
                let _ = fs::remove_file(file.path());
                return text;
            }
        }
    }
    None
}

#[test]
fn a_click_and_the_arrow_keys_choose_a_row() {
    let folders = folder_with(&[("C.md", "c"), ("B.md", "b"), ("A.md", "a")]);
    let session = Session::launch(&folders);
    session.expect_line("library 3");
    open_search(&session, "");
    let (left, top) = column(session.client_width());
    let second_row = top + 38.0 + 26.0 + 50.0 + 24.0;
    session.click(left + 100.0, second_row);
    session.type_text("1");
    folders.expect_file("B.md", "1b", PATIENCE);

    session.wait_until_idle();
    open_search(&session, "");
    session.expect_line("library 3");
    for key in [VK_DOWN, VK_DOWN, VK_DOWN, VK_DOWN, VK_UP] {
        session.press(&[key]);
    }
    session.press(&[VK_RETURN]);
    session.type_text("2");
    folders.expect_file("A.md", "2a", PATIENCE);
}

#[test]
fn search_replaces_the_note_on_the_screen() {
    let folders = folder_with(&[("Bread.md", "# Bread\nsome tea"), ("Tea.md", "# Tea\nx")]);
    let session = Session::launch(&folders);
    session.expect_line("library 2");
    open_search(&session, "");
    Shot::take(&session, "search-empty");
    session.type_text("tea");
    let shot = Shot::take(&session, "search");
    let page = page_color(&session);
    let (left, top) = column(shot.size().0);
    // The mark at the left edge of the selected row, which is the first one.
    // Rows reach 16 past the column, so that their text lines up with it. The column's edge is
    // rounded to a whole pixel.
    let mark = Area {
        left: left - 17.0,
        top: top + 38.0 + 26.0,
        right: left - 12.0,
        bottom: top + 38.0 + 26.0 + 48.0,
    };
    check_colors(&session, &shot, |x, y| {
        (mark.left..mark.right).contains(&x) && (mark.top..mark.bottom).contains(&y)
    });
    let accent = parse_color(&session.latest("caret "));
    assert!(
        shot.count(&mark, accent) > 15,
        "the selected row has no mark"
    );
    let row = |top: f32, height: f32| Area {
        left: left + 2.0,
        top,
        right: left + 618.0,
        bottom: top + height,
    };
    let first = top + 38.0 + 26.0;
    let rows = [
        ("the note with this title", row(first, 48.0)),
        ("the note with this text", row(first + 50.0, 78.0)),
    ];
    for (name, area) in &rows {
        let ink = shot.pixels(area).filter(|pixel| pixel.2 != page).count();
        assert!(ink > 50, "{name} is not in the results");
    }
    let below = shot
        .pixels(&row(first + 130.0, 48.0))
        .find(|pixel| pixel.2 != page);
    assert_eq!(below, None, "there are more rows than matching notes");
    let selected = |area: &Area| shot.pixels(area).next().unwrap().2 != page;
    assert!(
        selected(&rows[0].1) && !selected(&rows[1].1),
        "the first row is not selected"
    );
}

#[test]
fn markdown_is_styled() {
    let note = "# Title\nmmmmmmmm\n**mmmmmmmm**\n- [x] mmmm\n- [ ] mmmm\n- [x] \n";
    let folders = Folders::with_note(note);
    let session = Session::launch(&folders);
    let shot = Shot::take(&session, "styled");
    let (left, top) = column(shot.size().0);
    let (text, hint) = match session.latest("mode ").as_str() {
        "dark" => ([0xFF, 0xFF, 0xFF], [0xCC, 0xCC, 0xCC]),
        _ => ([0x1A, 0x1A, 0x1A], [0x5C, 0x5C, 0x5C]),
    };
    let accent = parse_color(&session.latest("caret "));
    let row = |from: f32, height: f32| Area {
        left,
        top: top + from,
        right: left + 620.0,
        bottom: top + from + height,
    };
    let margin = |area: Area| Area {
        left: left - 40.0,
        right: left - 4.0,
        ..area
    };
    let title = row(0.0, 38.0);
    let plain = row(52.0, 30.0);
    let bold = row(82.0, 30.0);
    let done = row(112.0, 30.0);
    let open = row(148.0, 30.0);

    assert!(shot.count(&title, text) > 0, "the title is missing");
    assert_eq!(
        shot.count(&title, hint),
        0,
        "the title's mark is in the column"
    );
    let mark = shot.count(&margin(title), hint);
    assert!(mark > 0, "the title's mark does not hang in the margin");
    let (thin, thick) = (shot.count(&plain, text), shot.count(&bold, text));
    assert!(
        thick as f32 > thin as f32 * 1.2,
        "bold text has {thick} full pixels and plain text {thin}"
    );
    assert!(shot.count(&bold, hint) > 0, "the ** are not dimmed");
    assert_eq!(shot.count(&done, text), 0, "a finished task is not dimmed");
    assert!(shot.count(&open, text) > 0, "an open task is dimmed");
    let filled = |row: &Area| {
        let inner = Area {
            left: left + 3.0,
            top: row.top + 9.0,
            right: left + 15.0,
            bottom: row.top + 21.0,
        };
        shot.count(&inner, accent)
    };
    assert_eq!(filled(&open), 0, "an open checkbox is not empty");
    assert!(filled(&done) > 50, "a ticked checkbox is not filled");
}

#[test]
fn the_next_launch_continues_the_note_in_the_same_place() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    session.type_text("Monday");
    let rect = RECT {
        left: 90,
        top: 70,
        right: 90 + 720,
        bottom: 70 + 540,
    };
    session.place(rect);
    session.close();

    let session = Session::launch(&folders);
    assert_eq!(session.rect(), rect, "the window is not where it was");
    session.type_text(", Tuesday");
    folders.expect_note("Monday, Tuesday", PATIENCE);
}

#[test]
fn alt_enter_does_not_leave_the_desktop() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    let before = session.rect();
    session.press(&[VK_MENU, VK_RETURN]);
    session.wait_until_idle();
    assert_eq!(session.rect(), before, "the window went full screen");
}

#[test]
fn a_second_start_shows_the_first_window_again() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    let _ = unsafe { ShowWindow(session.window, SW_MINIMIZE) };
    let mut second = session::command(&folders).spawn().unwrap();
    let deadline = Instant::now() + PATIENCE;
    while unsafe { IsIconic(session.window) }.as_bool() || second.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = second.kill();
            panic!("a second start opened another window or left the first one minimised");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn misspelled_words_are_marked_once_they_are_finished() {
    let folders =
        Folders::with_note("A korrektt word, `mispeled` code, #mispeled and [[mispeled]]");
    let session = Session::launch(&folders);
    assert_eq!(session.expect_line("misspelled "), "korrektt");

    // The word at the caret may still become right.
    session.press(&[VK_CONTROL, VK_END]);
    session.type_text("\nsome mispeled");
    session.wait_until_idle();
    assert_eq!(session.latest("misspelled "), "korrektt");
    session.type_text(" text");
    assert_eq!(session.expect_line("misspelled "), "korrektt|mispeled");
    Shot::take(&session, "spelling");

    // Shift+F10 opens the menu at the caret. The first row is the best suggestion.
    session.press(&[VK_CONTROL, VK_LEFT]);
    session.press(&[VK_LEFT]);
    session.press(&[VK_SHIFT, VK_F10]);
    session.expect_menu();
    session.press(&[VK_DOWN]);
    session.press(&[VK_RETURN]);
    let text = "A korrektt word, `mispeled` code, #mispeled and [[mispeled]]\nsome misspelled text";
    folders.expect_note(text, PATIENCE);
    session.close();
}

/// Windows 11 shows the snap layouts over a window that can be maximised, while the mouse is
/// where the window says that its Maximise button is.
#[test]
fn windows_can_show_snap_layouts_over_the_maximise_button() {
    let folders = Folders::with_note("one");
    let session = Session::launch(&folders);
    let style = unsafe { GetWindowLongPtrW(session.window, GWL_STYLE) } as u32;
    let needed = WS_MAXIMIZEBOX.0 | WS_THICKFRAME.0;
    assert_eq!(style & needed, needed);

    for maximized in [true, false] {
        // The second of three buttons, each 46 wide, so its middle is 69 from the right.
        let (x, y) = (session.client_width() - 69.0, 22.0);
        assert_eq!(session.hit_test(x, y), HTMAXBUTTON);
        session.click(x, y);
        let deadline = Instant::now() + PATIENCE;
        while unsafe { IsZoomed(session.window) }.as_bool() != maximized {
            assert!(Instant::now() < deadline, "maximised should be {maximized}");
            thread::sleep(Duration::from_millis(10));
        }
        session.wait_until_idle();
    }
    session.close();
}

#[test]
fn a_new_windows_theme_applies_at_once() {
    let folders = Folders::with_note(PARAGRAPH);
    let session = Session::launch(&folders);
    let theme = UserTheme::remember();
    let was_light = session.latest("mode ") == "light";
    for light in [!was_light, was_light] {
        theme.switch(light);
        let mode = session.expect_line("mode ");
        assert_eq!(mode, if light { "light" } else { "dark" });
        let shot = Shot::take(&session, if light { "light" } else { "dark" });
        check_only_text(&session, &shot);
    }
}

#[test]
fn closing_saves_the_last_keys() {
    let folders = Folders::with_note("Buy milk");
    let session = Session::launch(&folders);
    session.type_text(" and bread");
    session.close();
    folders.expect_note("Buy milk and bread", Duration::ZERO);
}

#[test]
fn a_change_by_another_program_appears_at_once_and_can_be_undone() {
    let folders = Folders::with_note("one two");
    let session = Session::launch(&folders);
    session.wait_until_idle();
    fs::write(folders.note(), "zero one two").unwrap();
    session.expect_line("frame ");
    session.type_text("!");
    folders.expect_note("zero one two!", PATIENCE);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_note("zero one two", PATIENCE);
    session.press(&[VK_CONTROL, VK_Z]);
    folders.expect_note("one two", PATIENCE);
    let files = fs::read_dir(folders.notes()).unwrap().count();
    assert_eq!(files, 1, "a change on one side only made a copy");
}

#[test]
fn a_note_that_another_program_creates_later_appears() {
    let folders = Folders::new();
    fs::create_dir(folders.notes()).unwrap();
    let session = Session::launch(&folders);
    session.wait_until_idle();
    fs::write(folders.note(), "theirs").unwrap();
    session.expect_line("frame ");
    session.type_text("!");
    folders.expect_note("theirs!", PATIENCE);
    let files = fs::read_dir(folders.notes()).unwrap().count();
    assert_eq!(files, 1, "the note was saved beside the one that appeared");
}

#[test]
fn changes_on_both_sides_are_both_kept() {
    let folders = Folders::with_note("both");
    let session = Session::launch(&folders);
    session.wait_until_idle();
    // Nobody else can open the note while the other program holds it like this, so the typed
    // text is certainly not saved before the other change.
    let mut other = fs::File::options()
        .write(true)
        .share_mode(0)
        .open(folders.note())
        .unwrap();
    session.type_text(" and ours");
    session.expect_line("frame ");
    other.write_all(b"both and theirs").unwrap();
    drop(other);

    folders.expect_note("both and ours", PATIENCE);
    let copy = folders.notes().join("Note (other version).md");
    assert_eq!(fs::read_to_string(copy).unwrap(), "both and theirs");
    session.wait_until_idle();
    check_only_text(&session, &Shot::take(&session, "both-kept"));
}

#[test]
fn a_note_that_cannot_be_saved_keeps_its_window() {
    let folders = Folders::new();
    fs::write(folders.notes(), "a file where the folder should be").unwrap();
    let session = Session::launch(&folders);
    session.type_text("Important");
    session.ask_to_close();
    session.expect_dialog();
    // The answer that Enter gives must be the safe one.
    session.press(&[VK_RETURN]);

    fs::remove_file(folders.notes()).unwrap();
    folders.expect_note("Important", PATIENCE);
    session.close();
}

#[test]
fn an_idle_window_uses_no_processor_time() {
    let folders = Folders::with_note(PARAGRAPH);
    let session = Session::launch(&folders);
    session.move_mouse(100.0, 200.0);
    session.move_mouse(120.0, 220.0);
    thread::sleep(3 * SECOND);
    session.wait_until_idle();

    let before = session.cpu_time();
    let lines = session.lines_during(3 * SECOND);
    let used = session.cpu_time() - before;
    assert!(lines.is_empty(), "Minchu drew while idle: {lines:?}");
    // Windows counts in steps of about 16 ms.
    let most = Duration::from_millis(50);
    assert!(used <= most, "Minchu used {used:?} in 3 idle seconds");
}

#[test]
fn the_window_shows_only_text() {
    let folders = Folders::new();
    let session = Session::launch(&folders);
    let shot = Shot::take(&session, "first-launch");
    check_only_text(&session, &shot);

    session.type_text(PARAGRAPH);
    let page = page_color(&session);
    let (width, height) = shot.size();
    let buttons = Area {
        left: width - 138.0,
        bottom: 44.0,
        ..shot.inside()
    };
    let footer = Area {
        top: height - 44.0,
        ..shot.inside()
    };
    session.move_mouse(width / 2.0, height / 2.0);
    session.move_mouse(width / 2.0 + 9.0, height / 2.0);
    let shot = Shot::take(&session, "chrome");
    check_only_text(&session, &shot);
    for (name, area) in [("buttons", &buttons), ("word count", &footer)] {
        let ink = shot.pixels(area).filter(|pixel| pixel.2 != page).count();
        assert!(ink > 20, "moving the mouse did not show the {name}");
    }

    session.type_text(" Good.");
    let shot = Shot::take(&session, "writing");
    check_only_text(&session, &shot);
    for (name, area) in [("buttons", &buttons), ("word count", &footer)] {
        let ink = shot.pixels(area).find(|pixel| pixel.2 != page);
        assert_eq!(ink, None, "typing did not hide the {name}");
    }

    let mut rect = session.rect();
    rect.right -= ((width - 480.0) * session.scale()).round() as i32;
    session.place(rect);
    let shot = Shot::take(&session, "narrow");
    assert_eq!(shot.size().0.round(), 480.0);
    check_only_text(&session, &shot);
}

#[test]
fn a_large_note_opens_and_takes_text() {
    let lines = (0..20_000).map(|line| format!("Line {line:05} of a note that is far too long.\n"));
    let note = String::from_iter(lines);
    let folders = Folders::with_note(&note);
    let session = Session::launch(&folders);
    session.type_text("The end");
    folders.expect_note(&format!("{note}The end"), PATIENCE);
    session.press(&[VK_CONTROL, VK_HOME]);
    session.type_text("The start\n");
    folders.expect_note(&format!("The start\n{note}The end"), PATIENCE);
}

fn column(width: f32) -> (f32, f32) {
    if width < 700.0 {
        (32.0, 64.0)
    } else {
        ((width - 620.0) / 2.0, 104.0)
    }
}

fn page_color(session: &Session) -> Color {
    match session.latest("mode ").as_str() {
        "dark" => [0x20, 0x20, 0x20],
        _ => [0xF3, 0xF3, 0xF3],
    }
}

fn check_only_text(session: &Session, shot: &Shot) {
    check_colors(session, shot, |_, _| false);
}

/// Like `check_only_text`, but `may_be_accent` says where else the accent may be.
fn check_colors(session: &Session, shot: &Shot, may_be_accent: impl Fn(f32, f32) -> bool) {
    let page = page_color(session);
    let caret = parse_color(&session.latest("caret "));
    let (width, height) = shot.size();
    let corner = Area {
        left: width - 24.0,
        top: height - 24.0,
        right: width - 20.0,
        bottom: height - 20.0,
    };
    let other = shot.pixels(&corner).find(|pixel| pixel.2 != page);
    assert_eq!(other, None, "the page is not {page:?}");

    let (left, top) = column(width);
    let first_line = Area {
        top,
        bottom: top + 30.0,
        ..shot.inside()
    };
    let ink = shot
        .pixels(&first_line)
        .filter(|pixel| ![page, caret].contains(&pixel.2))
        .map(|(x, ..)| x)
        .reduce(f32::min)
        .expect("the first line is empty");
    assert!(
        (left..left + 4.0).contains(&ink),
        "the text starts at {ink} instead of {left}"
    );

    let least = 40.0 * session.scale() * session.scale();
    let count = shot.count(&shot.inside(), caret);
    assert!(
        count as f32 >= least,
        "only {count} pixels have the caret's colour {caret:?}"
    );
    let colorful = shot
        .pixels(&shot.inside())
        .filter(|&(x, y, _)| !may_be_accent(x, y))
        .find(|pixel| pixel.2 != caret && saturation(pixel.2) > 24);
    assert_eq!(colorful, None, "something besides the caret has a colour");
}

/// Temporary: stages the pictures for the website.
#[test]
fn website_pictures() {
    let folders = folder_with(&[
        (
            "Sourdough.md",
            "# Sourdough\nFeed the starter the night before. #baking\n\n- [x] 100 g starter\n- [x] 350 g water\n- [ ] 500 g flour\n- [ ] 10 g salt\n\nFold **four times**, then rest overnight.\nFlour is on the [[Shopping]] list.",
        ),
        (
            "Shopping.md",
            "# Shopping\n- [ ] Bread flour\n- [x] Olive oil\n- [ ] Coffee beans",
        ),
        (
            "Focaccia.md",
            "# Focaccia\nUse leftover sourdough starter. #baking",
        ),
        (
            "Lisbon.md",
            "# Lisbon\nFind the sourdough bakery near the river. #travel",
        ),
        ("Garden.md", "# Garden\nPlant the tomatoes in May. #home"),
        (
            "Books.md",
            "# Books\nThe Summer Book, Tove Jansson. #reading",
        ),
    ]);
    let session = Session::launch_with(&folders, folders.notes().join("Sourdough.md"));
    session.expect_line("library 6");
    let mut rect = session.rect();
    rect.right = rect.left + (720.0 * session.scale()) as i32;
    rect.bottom = rect.top + (500.0 * session.scale()) as i32;
    session.place(rect);
    let theme = UserTheme::remember();
    for (light, name) in [(false, "dark"), (true, "light")] {
        if session.latest("mode ") != if light { "light" } else { "dark" } {
            theme.switch(light);
            session.expect_line("mode ");
        }
        Shot::take(&session, &format!("web-note-{name}"));
        open_search(&session, "sourdough");
        Shot::take(&session, &format!("web-search-{name}"));
        session.press(&[VK_ESCAPE]);
        open_search(&session, "#");
        Shot::take(&session, &format!("web-hashtags-{name}"));
        session.press(&[VK_ESCAPE]);
    }
}
