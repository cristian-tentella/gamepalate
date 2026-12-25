//! The pictures of the states asked for on the command line, taken without a click.

use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use gamepalate_app::ThemeChoice;
use iced::{Size, window::Screenshot};

use crate::{
    app::window_settings,
    studio::{found, picture_name, write_picture},
    studio_states::STATES,
};

const USAGE: &str = "gamepalate --foto <cartella> [--tema chiaro|scuro] [--misura 1280x800] <stato>...\n\
                     gamepalate --stati";
const ALL: &str = "tutti";
const NOT_ARRIVED: &str = "non-arrivato";
/// How long the page of a state stays still before its picture: the images come from the store.
const STILL: Duration = Duration::from_secs(3);
const TOO_LONG: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq)]
pub(crate) enum Command {
    /// The tools with their panel.
    Tools,
    /// The list of the states, without a window.
    States,
    Pictures(Request),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Request {
    pub folder: PathBuf,
    /// Of the app, in logical pixels.
    pub size: Size,
    pub shots: VecDeque<Shot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shot {
    /// The place in `STATES`.
    pub state: usize,
    pub theme: ThemeChoice,
}

impl Command {
    pub fn read(args: impl IntoIterator<Item = String>) -> anyhow::Result<Command> {
        let mut args = args.into_iter();
        let command = match args.next().as_deref() {
            None => return Ok(Command::Tools),
            Some("--stati") => Command::States,
            Some("--foto") => return Request::read(args).map(Command::Pictures),
            Some(other) => bail!("Argomento sconosciuto: {other}\n{USAGE}"),
        };
        ensure!(args.next().is_none(), "Argomenti di troppo\n{USAGE}");

        Ok(command)
    }
}

impl Request {
    fn read(mut args: impl Iterator<Item = String>) -> anyhow::Result<Request> {
        let folder = args
            .next()
            .filter(|folder| !folder.is_empty() && !folder.starts_with("--"))
            .with_context(|| format!("Manca la cartella\n{USAGE}"))?;
        let mut themes = vec![ThemeChoice::Light, ThemeChoice::Dark];
        let mut size = window_settings(None).size;
        let mut searches = Vec::new();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--tema" => {
                    themes = match args.next().as_deref() {
                        Some("chiaro") => vec![ThemeChoice::Light],
                        Some("scuro") => vec![ThemeChoice::Dark],
                        _ => bail!("Il tema è chiaro o scuro\n{USAGE}"),
                    }
                }
                "--misura" => size = read_size(args.next().as_deref())?,
                option if option.starts_with("--") => {
                    bail!("Argomento sconosciuto: {option}\n{USAGE}")
                }
                _ => searches.push(arg),
            }
        }

        let states = states_found(&searches)?;
        let shots = themes
            .into_iter()
            .flat_map(|theme| states.iter().map(move |&state| Shot { state, theme }))
            .collect();

        Ok(Request {
            folder: std::path::absolute(folder)?,
            size,
            shots,
        })
    }
}

fn read_size(typed: Option<&str>) -> anyhow::Result<Size> {
    let (width, height) = typed
        .and_then(|typed| typed.split_once('x'))
        .and_then(|(width, height)| Some((width.parse::<u16>().ok()?, height.parse::<u16>().ok()?)))
        .with_context(|| format!("La misura si scrive come 1280x800\n{USAGE}"))?;
    let size = Size::new(f32::from(width), f32::from(height));
    if let Some(least) = window_settings(None).min_size {
        ensure!(
            size.width >= least.width && size.height >= least.height,
            "La finestra dell'app è almeno {}x{}",
            least.width,
            least.height
        );
    }

    Ok(size)
}

/// In the order of `STATES`, each once.
fn states_found(searches: &[String]) -> anyhow::Result<Vec<usize>> {
    ensure!(
        searches.iter().any(|search| !search.trim().is_empty()),
        "Quali stati? L'elenco è in --stati, e «{ALL}» li prende tutti\n{USAGE}"
    );
    let mut places = Vec::new();
    for search in searches {
        let search = match search.trim() {
            "" => continue,
            ALL => "",
            search => search,
        };
        let before = places.len();
        places.extend(found(search).map(|(place, _)| place));
        ensure!(places.len() > before, "Nessuno stato per «{search}»");
    }
    places.sort_unstable();
    places.dedup();

    Ok(places)
}

pub(crate) fn print_states() {
    for state in STATES {
        println!("{}, {}", state.group, state.name);
    }
}

/// What is left of the pictures when the window is closed.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    written: Vec<PathBuf>,
    problems: Vec<String>,
}

impl Outcome {
    /// The files on the output, one on each line, and an error if a state is missing.
    pub fn report(&self, asked: usize) -> anyhow::Result<()> {
        for path in &self.written {
            println!("{}", path.display());
        }
        for problem in &self.problems {
            eprintln!("{problem}");
        }
        ensure!(
            self.problems.is_empty() && self.written.len() == asked,
            "Non tutte le {asked} foto sono riuscite"
        );

        Ok(())
    }
}

/// What to do after a tick.
#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    Wait,
    Open(Shot),
    Take,
    End,
}

/// The states to photograph, one after the other.
pub(crate) struct Album {
    folder: PathBuf,
    size: Size,
    shots: VecDeque<Shot>,
    current: Option<Current>,
    outcome: Rc<RefCell<Outcome>>,
}

struct Current {
    shot: Shot,
    opened: Instant,
    still_since: Option<Instant>,
    /// Whether the state had arrived, once its picture is asked for.
    taken: Option<bool>,
}

impl Album {
    pub fn new(request: Request) -> anyhow::Result<(Album, Rc<RefCell<Outcome>>)> {
        fs::create_dir_all(&request.folder)
            .with_context(|| format!("Non si crea {}", request.folder.display()))?;
        let outcome = Rc::default();
        let album = Album {
            folder: request.folder,
            size: request.size,
            shots: request.shots,
            current: None,
            outcome: Rc::clone(&outcome),
        };

        Ok((album, outcome))
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// `arrived` is of the state open now.
    pub fn tick(&mut self, arrived: bool, now: Instant) -> Next {
        let Some(current) = &mut self.current else {
            let Some(shot) = self.shots.pop_front() else {
                return Next::End;
            };
            self.current = Some(Current {
                shot,
                opened: now,
                still_since: None,
                taken: None,
            });
            return Next::Open(shot);
        };
        if current.taken.is_some() {
            return Next::Wait;
        }
        let ready = if arrived {
            now - *current.still_since.get_or_insert(now) >= STILL
        } else {
            current.still_since = None;
            now - current.opened >= TOO_LONG
        };
        if !ready {
            return Next::Wait;
        }
        current.taken = Some(arrived);

        Next::Take
    }

    /// The state could not open: the one after takes its place.
    pub fn skip(&mut self, why: &str) {
        if let Some(current) = self.current.take() {
            self.problem(format!("{}: {why}", name(current.shot)));
        }
    }

    pub fn pictured(&mut self, screenshot: &Screenshot) {
        let Some(current) = self.current.take() else {
            return;
        };
        let name = name(current.shot);
        let arrived = format!("{name}.png");
        let not_arrived = format!("{name}-{NOT_ARRIVED}.png");
        let (file, other) = if current.taken == Some(true) {
            (arrived, not_arrived)
        } else {
            self.problem(format!("{name}: lo stato non è arrivato"));
            (not_arrived, arrived)
        };
        let taken = Size::new(
            screenshot.size.width as f32 / screenshot.scale_factor,
            screenshot.size.height as f32 / screenshot.scale_factor,
        );
        if (taken.width - self.size.width).abs() > 1.0
            || (taken.height - self.size.height).abs() > 1.0
        {
            self.problem(format!(
                "{name}: la finestra è {}x{}, non {}x{}",
                taken.width, taken.height, self.size.width, self.size.height
            ));
        }

        let path = self.folder.join(file);
        match save(&path, screenshot) {
            Ok(()) => {
                // The one of before, with the other outcome, would pass for a picture of now
                let _ = fs::remove_file(self.folder.join(other));
                self.outcome.borrow_mut().written.push(path);
            }
            Err(error) => self.problem(format!("{}: {error}", path.display())),
        }
    }

    fn problem(&self, line: String) {
        self.outcome.borrow_mut().problems.push(line);
    }
}

fn name(shot: Shot) -> String {
    picture_name(STATES.get(shot.state), shot.theme)
}

/// Over the picture of before: who looks wants the last one.
fn save(path: &Path, screenshot: &Screenshot) -> std::io::Result<()> {
    write_picture(&mut fs::File::create(path)?, screenshot)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn read(args: &[&str]) -> anyhow::Result<Command> {
        Command::read(args.iter().map(ToString::to_string))
    }

    fn request(args: &[&str]) -> Request {
        match read(&[&["--foto", "foto"], args].concat()).unwrap() {
            Command::Pictures(request) => request,
            command => panic!("{command:?}"),
        }
    }

    fn names(request: &Request) -> Vec<&'static str> {
        request
            .shots
            .iter()
            .map(|shot| STATES[shot.state].name)
            .collect()
    }

    #[test]
    fn without_arguments_the_tools_open_as_always() {
        assert_eq!(read(&[]).unwrap(), Command::Tools);
        assert_eq!(read(&["--stati"]).unwrap(), Command::States);
    }

    #[test]
    fn a_state_is_photographed_in_both_themes_unless_one_is_chosen() {
        let both = request(&["benvenuto"]);
        assert_eq!(names(&both), ["Benvenuto", "Benvenuto"]);
        assert_eq!(both.shots[0].theme, ThemeChoice::Light);
        assert_eq!(both.shots[1].theme, ThemeChoice::Dark);
        assert_eq!(both.size, window_settings(None).size);
        assert!(both.folder.is_absolute());

        let dark = request(&["--tema", "scuro", "--misura", "1000x700", "benvenuto"]);
        assert_eq!(dark.shots.len(), 1);
        assert_eq!(dark.shots[0].theme, ThemeChoice::Dark);
        assert_eq!(dark.size, Size::new(1000.0, 700.0));
    }

    #[test]
    fn the_searches_add_up_and_take_each_state_once() {
        let found = request(&[
            "--tema",
            "chiaro",
            "primo avvio paese",
            "primo avvio benvenuto",
            "BENV",
        ]);
        assert_eq!(names(&found), ["Benvenuto", "Paese"]);

        let all = request(&["--tema", "chiaro", "tutti"]);
        assert_eq!(all.shots.len(), STATES.len());
    }

    #[test]
    fn every_line_of_the_list_finds_its_state() {
        for (place, state) in STATES.iter().enumerate() {
            let line = format!("{}, {}", state.group, state.name);
            assert!(states_found(&[line]).unwrap().contains(&place));
        }
    }

    #[test]
    fn what_is_missing_or_wrong_is_an_error() {
        for args in [
            &["--foto"][..],
            &["--foto", "--tema", "chiaro", "paese"],
            &["--foto", "foto"],
            &["--foto", "foto", " "],
            &["--foto", "foto", "paese", "nessuno stato così"],
            &["--foto", "foto", "--tema", "blu", "paese"],
            &["--foto", "foto", "--misura", "1280", "paese"],
            &["--foto", "foto", "--misura", "300x200", "paese"],
            &["--foto", "foto", "--altro", "paese"],
            &["--stati", "paese"],
            &["paese"],
        ] {
            assert!(read(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn every_state_has_a_file_of_its_own() {
        let files: HashSet<String> = request(&["tutti"]).shots.into_iter().map(name).collect();
        assert_eq!(files.len(), STATES.len() * 2);
    }

    fn picture() -> Screenshot {
        Screenshot::new(vec![0u8; 4 * 1280 * 800], Size::new(1280, 800), 1.0)
    }

    #[test]
    fn a_picture_waits_for_the_state_to_arrive_and_stay_still() {
        let dir = tempfile::tempdir().unwrap();
        let mut request = request(&["--tema", "chiaro", "benvenuto"]);
        request.folder = dir.path().join("foto");
        let (mut album, outcome) = Album::new(request).unwrap();
        let start = Instant::now();

        assert!(matches!(album.tick(false, start), Next::Open(_)));
        assert_eq!(album.tick(false, start + STILL), Next::Wait);
        let arrived = start + STILL * 2;
        assert_eq!(album.tick(true, arrived), Next::Wait);
        assert_eq!(album.tick(true, arrived + STILL), Next::Take);
        assert_eq!(album.tick(true, arrived + STILL), Next::Wait, "asked once");

        let path = dir
            .path()
            .join("foto")
            .join("primo-avvio-benvenuto-chiaro.png");
        fs::write(&path, "the one of before").unwrap();
        let not_arrived = path.with_file_name("primo-avvio-benvenuto-chiaro-non-arrivato.png");
        fs::write(&not_arrived, "the one of before").unwrap();
        album.pictured(&picture());
        assert!(fs::read(&path).unwrap().starts_with(b"\x89PNG"));
        assert!(!not_arrived.exists(), "it arrived now");
        assert_eq!(album.tick(true, arrived), Next::End);
        assert_eq!(outcome.borrow().written, [path]);
        assert!(outcome.borrow().report(1).is_ok());
        assert!(outcome.borrow().report(2).is_err(), "the window was closed");
    }

    #[test]
    fn a_state_that_does_not_arrive_is_photographed_and_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut request = request(&["benvenuto"]);
        request.folder = dir.path().to_path_buf();
        let (mut album, outcome) = Album::new(request).unwrap();
        let start = Instant::now();

        let arrived = dir.path().join("primo-avvio-benvenuto-chiaro.png");
        fs::write(&arrived, "the one of before").unwrap();
        album.tick(false, start);
        assert_eq!(album.tick(false, start + TOO_LONG), Next::Take);
        album.pictured(&picture());
        assert!(
            dir.path()
                .join("primo-avvio-benvenuto-chiaro-non-arrivato.png")
                .exists()
        );
        assert!(!arrived.exists(), "it did not arrive now");
        assert!(
            matches!(album.tick(false, start), Next::Open(_)),
            "the others go on"
        );
        album.skip("rotto");
        assert_eq!(album.tick(false, start), Next::End);
        assert_eq!(outcome.borrow().problems.len(), 2);
        assert!(outcome.borrow().report(2).is_err());
    }
}
