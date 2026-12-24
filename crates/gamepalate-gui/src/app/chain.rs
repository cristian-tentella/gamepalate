use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use gamepalate_app::{AppId, GameView, Gamepalate, TrailerPlace};
use iced::{Element, Size, Subscription, Task, widget::image};

use super::{
    Message,
    game_page::{self, GamePage},
    more_like::{self, MoreLikePanel},
};

/// A step of a chain, or a picture on its way: what comes back for one that is gone is told
/// apart from the one of now, even of the same game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StepId(u64);

impl StepId {
    pub fn next() -> StepId {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        StepId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The games and the lists opened one from the other over a page. The last one is on the screen,
/// and Esc goes back through the others.
pub struct Chain {
    step: StepId,
    top: Top,
    below: Vec<Kept>,
    /// The first game was picked in Browse: the last way back goes to it.
    from_browse: bool,
    /// The page under the chain, blurred, while the window keeps its size.
    backdrop: Option<image::Handle>,
    changed: bool,
}

enum Top {
    Game(Box<GamePage>),
    List(Box<MoreLikePanel>),
}

/// A game is opened again from its id, so pictures and trailers don't pile up. A list is kept as
/// it is.
enum Kept {
    Game(AppId, String),
    List(StepId, Box<MoreLikePanel>),
}

impl Chain {
    /// The game whose page is on the screen.
    #[cfg(all(test, feature = "studio"))]
    pub(crate) fn game(&self) -> Option<AppId> {
        match &self.top {
            Top::Game(page) => Some(page.id()),
            Top::List(_) => None,
        }
    }

    /// `None` for a game out of the catalog, which has no page.
    pub fn from_game(
        gamepalate: &Arc<Gamepalate>,
        id: AppId,
        backdrop: Option<image::Handle>,
        from_browse: bool,
    ) -> Option<(Chain, Task<Message>)> {
        let (page, task) = GamePage::new(gamepalate, id)?;
        Some(Chain::start(
            Top::Game(Box::new(page)),
            backdrop,
            from_browse,
            |step| task.map(move |message| Message::GamePage(step, message)),
        ))
    }

    /// `None` for a game out of the catalog, which has no list.
    pub fn from_list(
        gamepalate: &Arc<Gamepalate>,
        id: AppId,
        backdrop: Option<image::Handle>,
    ) -> Option<(Chain, Task<Message>)> {
        let (panel, task) = MoreLikePanel::new(gamepalate, id)?;
        Some(Chain::start(
            Top::List(Box::new(panel)),
            backdrop,
            false,
            |step| task.map(move |message| Message::MoreLike(step, message)),
        ))
    }

    fn start(
        top: Top,
        backdrop: Option<image::Handle>,
        from_browse: bool,
        task: impl FnOnce(StepId) -> Task<Message>,
    ) -> (Chain, Task<Message>) {
        let step = StepId::next();
        let chain = Chain {
            step,
            top,
            below: Vec::new(),
            from_browse,
            backdrop,
            changed: false,
        };
        (chain, task(step))
    }

    /// The page of a game over the list it was picked in. A game no longer in the catalog leaves
    /// the list where it is.
    pub fn open_game(&mut self, gamepalate: &Arc<Gamepalate>, id: AppId) -> Task<Message> {
        match GamePage::new(gamepalate, id) {
            Some((page, task)) => {
                self.push(Top::Game(Box::new(page)));
                self.game_task(task)
            }
            None => Task::none(),
        }
    }

    /// The games like the one on the screen, over its page.
    pub fn open_list(&mut self, gamepalate: &Arc<Gamepalate>) -> Task<Message> {
        let Top::Game(page) = &self.top else {
            return Task::none();
        };
        match MoreLikePanel::new(gamepalate, page.id()) {
            Some((panel, task)) => {
                self.push(Top::List(Box::new(panel)));
                self.list_task(task)
            }
            None => Task::none(),
        }
    }

    /// Only the nearest list below keeps its covers: the others load them again on the way back.
    fn push(&mut self, top: Top) {
        let step = std::mem::replace(&mut self.step, StepId::next());
        let left = match std::mem::replace(&mut self.top, top) {
            Top::Game(page) => Kept::Game(page.id(), page.name().to_string()),
            Top::List(panel) => {
                for kept in &mut self.below {
                    if let Kept::List(_, panel) = kept {
                        panel.drop_covers();
                    }
                }
                Kept::List(step, panel)
            }
        };
        self.below.push(left);
    }

    /// One step back. `None` when there is none: the chain is over.
    pub fn back(&mut self, gamepalate: &Arc<Gamepalate>) -> Option<Task<Message>> {
        loop {
            match self.below.pop()? {
                Kept::List(step, mut panel) => {
                    let task = panel.come_back();
                    self.step = step;
                    self.top = Top::List(panel);
                    return Some(self.list_task(task));
                }
                // Out of the catalog since: the step before it is the way back
                Kept::Game(id, _) => {
                    if let Some((page, task)) = GamePage::new(gamepalate, id) {
                        self.step = StepId::next();
                        self.top = Top::Game(Box::new(page));
                        return Some(self.game_task(task));
                    }
                }
            }
        }
    }

    fn game_task(&self, task: Task<game_page::Message>) -> Task<Message> {
        let step = self.step;
        task.map(move |message| Message::GamePage(step, message))
    }

    fn list_task(&self, task: Task<more_like::Message>) -> Task<Message> {
        let step = self.step;
        task.map(move |message| Message::MoreLike(step, message))
    }

    /// `None` for a page no longer on the screen.
    pub fn update_game(
        &mut self,
        step: StepId,
        message: game_page::Message,
    ) -> Option<game_page::Action> {
        match &mut self.top {
            Top::Game(page) if self.step == step => Some(page.update(message)),
            _ => None,
        }
    }

    /// A list under another step only takes the covers that were on their way.
    pub fn update_list(&mut self, step: StepId, message: more_like::Message) -> more_like::Action {
        if let Top::List(panel) = &mut self.top
            && self.step == step
        {
            return panel.update(message);
        }
        let kept = self.below.iter_mut().find_map(|kept| match kept {
            Kept::List(of, panel) if *of == step => Some(panel),
            _ => None,
        });
        more_like::Action::Run(match kept {
            Some(panel) => panel.cover_came(message),
            None => Task::none(),
        })
    }

    /// A game was changed in its page: every list shows where it stands now, and so does its page
    /// if it was opened again before the change was saved. `None` for one out of the catalog.
    pub fn game_changed(&mut self, game: Option<&GameView>) {
        self.changed = true;
        let Some(game) = game else {
            return;
        };
        for panel in self.lists() {
            panel.game_changed(game);
        }
        if let Top::Game(page) = &mut self.top {
            page.game_changed(game);
        }
    }

    fn lists(&mut self) -> impl Iterator<Item = &mut MoreLikePanel> {
        let top = match &mut self.top {
            Top::List(panel) => Some(&mut **panel),
            Top::Game(_) => None,
        };
        let below = self.below.iter_mut().filter_map(|kept| match kept {
            Kept::List(_, panel) => Some(&mut **panel),
            Kept::Game(..) => None,
        });

        below.chain(top)
    }

    /// The lists keep their rows, and use the new facade from the next filter.
    pub fn use_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) -> Task<Message> {
        for panel in self.lists() {
            panel.use_gamepalate(gamepalate);
        }
        match &mut self.top {
            Top::Game(page) => {
                let task = page.use_gamepalate(gamepalate);
                self.game_task(task)
            }
            Top::List(_) => Task::none(),
        }
    }

    pub fn shows(&self, step: StepId) -> bool {
        self.step == step
    }

    pub fn changed(&self) -> bool {
        self.changed
    }

    pub fn started_in_browse(&self) -> bool {
        self.from_browse
    }

    pub fn backdrop(&self) -> Option<image::Handle> {
        self.backdrop.clone()
    }

    /// The blurred page no longer fits the window: the veil stays alone.
    pub fn resized(&mut self) {
        self.backdrop = None;
        if let Top::Game(page) = &mut self.top {
            page.resized();
        }
    }

    pub fn place_trailers(&mut self, place: TrailerPlace) -> Task<Message> {
        match &mut self.top {
            Top::Game(page) => {
                let task = page.place_trailers(place);
                self.game_task(task)
            }
            Top::List(_) => Task::none(),
        }
    }

    /// The search over the page of a game stops its trailer and its videos.
    pub fn cover(&mut self, covered: bool) {
        if let Top::Game(page) = &mut self.top {
            if covered {
                page.stop_trailer();
            }
            page.cover(covered);
        }
    }

    pub fn subscription(&self, keys: bool) -> Subscription<Message> {
        match &self.top {
            Top::Game(page) => page
                .subscription(keys)
                .with(self.step)
                .map(|(step, message)| Message::GamePage(step, message)),
            Top::List(panel) => panel
                .subscription(keys)
                .with(self.step)
                .map(|(step, message)| Message::MoreLike(step, message)),
        }
    }

    /// `page` names what is under the whole chain.
    pub fn view(&self, scale: f32, area: Size, page: &str) -> Element<'_, Message> {
        let step = self.step;
        let under = self.under(page);
        let backdrop = self.backdrop.as_ref();
        match &self.top {
            Top::Game(page) => page
                .view(scale, area, backdrop, &under)
                .map(move |message| Message::GamePage(step, message)),
            Top::List(panel) => panel
                .view(area, backdrop, &under)
                .map(move |message| Message::MoreLike(step, message)),
        }
    }

    /// What Esc goes back to.
    fn under(&self, page: &str) -> String {
        match self.below.last() {
            Some(Kept::Game(_, name)) => name.clone(),
            Some(Kept::List(_, panel)) => format!("More like {}", panel.name()),
            None => page.to_string(),
        }
    }
}

#[cfg(any(test, feature = "studio"))]
impl Chain {
    pub fn list(&self) -> Option<(StepId, &MoreLikePanel)> {
        match &self.top {
            Top::List(panel) => Some((self.step, panel)),
            Top::Game(_) => None,
        }
    }
}

#[cfg(test)]
impl Chain {
    pub fn page(&self) -> Option<(StepId, &GamePage)> {
        match &self.top {
            Top::Game(page) => Some((self.step, page)),
            Top::List(_) => None,
        }
    }

    pub fn depth(&self) -> usize {
        self.below.len() + 1
    }

    pub fn label(&self, page: &str) -> String {
        self.under(page)
    }

    pub fn kept_covers(&self) -> Vec<usize> {
        self.below
            .iter()
            .filter_map(|kept| match kept {
                Kept::List(_, panel) => Some(panel.covers_kept()),
                Kept::Game(..) => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_app::{MoreLikeMode, RefineMode, TagId, VoteKind, discover::Side};
    use gamepalate_core::game::Game;
    use iced::window;

    use super::{
        super::{App, Over, Page, Screen, more_like::tests as fixture, search, under_name},
        *,
    };
    use crate::{
        new_version::NewVersions,
        screen::{discover, refine, votes},
    };

    const ONE: AppId = AppId(1);
    const TWO: AppId = AppId(2);
    const THREE: AppId = AppId(3);
    const FOUR: AppId = AppId(4);

    /// Votes on the screen with games 1 and 3 in it, the second one selected.
    fn app() -> (tempfile::TempDir, App) {
        app_with(fixture::games())
    }

    fn app_with(games: Vec<Game>) -> (tempfile::TempDir, App) {
        let (dir, gamepalate) = fixture::open(games);
        for id in [ONE, THREE] {
            gamepalate
                .vote(id, VoteKind::WouldTry, false, false, None)
                .unwrap();
        }
        let mut app = App::empty(None, NewVersions::new(None, false));
        app.gamepalate = Some(gamepalate);
        let _task = app.open(Page::Votes);
        send(&mut app, Message::Votes(votes::Message::Next));

        (dir, app)
    }

    fn send(app: &mut App, message: Message) {
        let _task = app.update(message);
    }

    fn chain(app: &App) -> &Chain {
        app.chain.as_ref().expect("the chain is over")
    }

    fn to_page(app: &mut App, message: game_page::Message) {
        let (step, _) = chain(app).page().expect("a list is on the screen");
        send(app, Message::GamePage(step, message));
    }

    fn to_list(app: &mut App, message: more_like::Message) {
        let (step, _) = chain(app).list().expect("a game is on the screen");
        send(app, Message::MoreLike(step, message));
    }

    fn esc(app: &mut App) {
        match chain(app).page() {
            Some(_) => to_page(app, game_page::Message::Back),
            None => to_list(app, more_like::Message::Back),
        }
    }

    fn page_id(app: &App) -> Option<AppId> {
        chain(app).page().map(|(_, page)| page.id())
    }

    fn label(app: &App) -> String {
        let chain = chain(app);
        chain.label(under_name(app.page(), chain.started_in_browse()))
    }

    fn votes(app: &App) -> &votes::Votes {
        match &app.screen {
            Screen::Votes(votes) => votes,
            _ => panic!("Votes is not on the screen"),
        }
    }

    /// The vote as the page gives it: saved in the data, then told by the page of `step`.
    fn vote(app: &mut App, step: StepId, id: AppId, kind: VoteKind) {
        let gamepalate = app.gamepalate.clone().unwrap();
        gamepalate.vote(id, kind, false, false, None).unwrap();
        let game = gamepalate.game_view(id);
        send(
            app,
            Message::GamePage(
                step,
                game_page::Message::Saved(String::new(), false, Ok(game)),
            ),
        );
    }

    /// The list of the selected game of Votes.
    fn open_likes(app: &mut App) -> AppId {
        let id = votes(app).selected().unwrap();
        send(app, Message::Votes(votes::Message::MoreLike));
        assert!(chain(app).list().is_some());
        id
    }

    fn browse(app: &mut App) {
        for message in [search::Message::Toggle, search::Message::SwitchMode] {
            send(app, Message::Search(message));
        }
        assert!(app.search.browsing());
    }

    #[tokio::test]
    async fn esc_closes_what_is_open_on_top_then_goes_up_one_step_at_a_time() {
        let (_dir, mut app) = app();
        let first = open_likes(&mut app);
        assert_eq!(label(&app), "Votes");
        to_list(&mut app, more_like::Message::Pick(TWO));
        assert_eq!(label(&app), format!("More like Game {}", first.0));
        to_page(&mut app, game_page::Message::MoreLike);
        assert_eq!(label(&app), "Game 2");
        assert_eq!(chain(&app).depth(), 3);

        to_list(&mut app, more_like::Message::OrderMenu(true));
        esc(&mut app);
        assert_eq!(chain(&app).depth(), 3, "the menu closes first");
        esc(&mut app);
        assert_eq!(page_id(&app), Some(TWO));

        to_page(&mut app, game_page::Message::FamilyMenu(true));
        esc(&mut app);
        assert_eq!(page_id(&app), Some(TWO), "the menu closes first");
        to_page(
            &mut app,
            game_page::Message::Showcase(crate::screen::showcase::Message::ToggleAbout),
        );
        esc(&mut app);
        assert_eq!(page_id(&app), Some(TWO), "the sheet closes first");
        esc(&mut app);
        assert_eq!(chain(&app).depth(), 1);
        assert!(chain(&app).list().is_some());
        esc(&mut app);
        assert!(app.chain.is_none());
        assert_eq!(app.page(), Some(Page::Votes));
        assert_eq!(votes(&app).selected(), Some(first));
    }

    #[tokio::test]
    async fn a_list_comes_back_as_it_was_and_a_vote_changes_only_its_row() {
        let (_dir, mut app) = app();
        open_likes(&mut app);
        to_list(&mut app, more_like::Message::Mode(MoreLikeMode::NewToYou));
        to_list(&mut app, more_like::Message::Tag(TagId(2)));
        to_list(&mut app, more_like::Message::Down);
        let (step, list) = chain(&app).list().unwrap();
        let before = list.state();
        assert_eq!(before.2, Some(0));
        let picked = before.1[0];

        to_list(&mut app, more_like::Message::Submit);
        assert_eq!(page_id(&app), Some(picked));
        let (page, _) = chain(&app).page().unwrap();
        vote(&mut app, page, picked, VoteKind::NotForMe);
        esc(&mut app);

        let (back, list) = chain(&app).list().unwrap();
        assert_eq!(back, step);
        assert_eq!(list.state(), before);
        assert!(list.tag_lit(TagId(2)));
        assert_eq!(
            list.row_of(picked).unwrap().game.standing,
            app.gamepalate
                .as_ref()
                .unwrap()
                .game_view(picked)
                .unwrap()
                .standing
        );
        assert!(list.row_of(picked).unwrap().game.standing.is_some());
    }

    #[tokio::test]
    async fn a_game_opens_again_from_scratch() {
        let (_dir, mut app) = app();
        send(&mut app, Message::Search(search::Message::Pick(TWO)));
        let (first, _) = chain(&app).page().unwrap();
        to_page(
            &mut app,
            game_page::Message::Showcase(crate::screen::showcase::Message::ToggleAbout),
        );
        esc(&mut app);
        to_page(&mut app, game_page::Message::MoreLike);
        esc(&mut app);

        let (again, page) = chain(&app).page().unwrap();
        assert_eq!(page.id(), TWO);
        assert_ne!(
            again, first,
            "nothing asked by the first page reaches this one"
        );
    }

    #[tokio::test]
    async fn the_page_under_is_made_again_once_at_the_end_of_the_chain() {
        let (_dir, mut app) = app();
        let first = open_likes(&mut app);
        to_list(&mut app, more_like::Message::Pick(TWO));
        to_page(&mut app, game_page::Message::MoreLike);
        to_list(&mut app, more_like::Message::Pick(FOUR));
        let (step, _) = chain(&app).page().unwrap();
        vote(&mut app, step, FOUR, VoteKind::WouldTry);

        while app.chain.is_some() {
            assert_eq!(votes(&app).vote_of(FOUR), None, "not before the end");
            esc(&mut app);
        }
        assert_eq!(votes(&app).vote_of(FOUR), Some(VoteKind::WouldTry));
        assert_eq!(votes(&app).selected(), Some(first));
    }

    #[tokio::test]
    async fn another_page_throws_the_chain_away_and_the_search_only_when_used() {
        let (_dir, mut app) = app();
        open_likes(&mut app);
        to_list(&mut app, more_like::Message::Pick(TWO));
        to_page(&mut app, game_page::Message::MoreLike);

        for _ in 0..2 {
            send(&mut app, Message::Search(search::Message::Toggle));
            assert_eq!(chain(&app).depth(), 3);
        }
        assert!(chain(&app).list().is_some());

        send(&mut app, Message::Search(search::Message::Toggle));
        send(&mut app, Message::Search(search::Message::Pick(FOUR)));
        assert_eq!((page_id(&app), chain(&app).depth()), (Some(FOUR), 1));
        assert_eq!(label(&app), "Votes");

        to_page(&mut app, game_page::Message::MoreLike);
        send(&mut app, Message::Navigate(Page::Votes));
        assert!(app.chain.is_none(), "Ctrl+3 on Votes");

        open_likes(&mut app);
        send(&mut app, Message::Navigate(Page::Library));
        assert!(app.chain.is_none());
        assert_eq!(app.page(), Some(Page::Library));
    }

    #[tokio::test]
    async fn a_chain_from_browse_goes_back_to_browse() {
        let (_dir, mut app) = app();
        browse(&mut app);
        send(&mut app, Message::Search(search::Message::Pick(TWO)));
        assert_eq!(label(&app), "Browse");
        to_page(&mut app, game_page::Message::MoreLike);
        to_list(&mut app, more_like::Message::Pick(THREE));
        let (step, _) = chain(&app).page().unwrap();
        vote(&mut app, step, THREE, VoteKind::NotForMe);
        // The search opened and closed in the middle leaves the way back
        send(&mut app, Message::Search(search::Message::Toggle));
        send(&mut app, Message::Search(search::Message::Toggle));

        for _ in 0..2 {
            esc(&mut app);
            assert!(!app.search.is_open());
        }
        assert_eq!((page_id(&app), label(&app).as_str()), (Some(TWO), "Browse"));
        esc(&mut app);
        assert!(app.chain.is_none());
        assert!(app.search.browsing());
        let now = app.gamepalate.as_ref().unwrap().game_view(THREE).unwrap();
        assert!(now.standing.is_some());
        assert_eq!(app.search.standing_in_browse(THREE), now.standing);
    }

    #[tokio::test]
    async fn a_vote_at_the_third_step_shows_in_every_list_below() {
        let (_dir, mut app) = app();
        send(&mut app, Message::Search(search::Message::Pick(ONE)));
        to_page(&mut app, game_page::Message::MoreLike);
        to_list(&mut app, more_like::Message::Pick(TWO));
        to_page(&mut app, game_page::Message::MoreLike);
        to_list(&mut app, more_like::Message::Pick(FOUR));
        let (step, _) = chain(&app).page().unwrap();
        vote(&mut app, step, FOUR, VoteKind::WouldTry);

        let now = app.gamepalate.as_ref().unwrap().game_view(FOUR).unwrap();
        let mut seen = 0;
        for panel in app.chain.as_mut().unwrap().lists() {
            assert_eq!(panel.row_of(FOUR).unwrap().game.standing, now.standing);
            seen += 1;
        }
        assert_eq!(seen, 2);
        while app.chain.is_some() {
            esc(&mut app);
        }
        assert_eq!(votes(&app).vote_of(FOUR), Some(VoteKind::WouldTry));
    }

    #[tokio::test]
    async fn a_vote_saved_after_the_page_closed_still_counts() {
        let (_dir, mut app) = app();
        open_likes(&mut app);
        to_list(&mut app, more_like::Message::Pick(FOUR));
        let (step, _) = chain(&app).page().unwrap();
        esc(&mut app);
        vote(&mut app, step, FOUR, VoteKind::NotForMe);
        assert!(chain(&app).changed());
        let row = chain(&app).list().unwrap().1.row_of(FOUR).unwrap();
        assert!(row.game.standing.is_some());

        esc(&mut app);
        vote(&mut app, step, FOUR, VoteKind::WouldTry);
        assert!(app.chain.is_none());
        assert_eq!(votes(&app).vote_of(FOUR), Some(VoteKind::WouldTry));
    }

    #[tokio::test]
    async fn a_vote_saved_across_an_update_shows_the_prices_and_the_library_of_now() {
        let (_dir, mut app) = app();
        open_likes(&mut app);
        to_list(&mut app, more_like::Message::Pick(FOUR));
        let (step, _) = chain(&app).page().unwrap();
        let before = app.gamepalate.clone().unwrap();
        before
            .vote(FOUR, VoteKind::WouldTry, false, false, None)
            .unwrap();
        let old = before.game_view(FOUR).unwrap();

        let mut games = fixture::games();
        games[3].price.original_cents = 9900;
        let (_other, now) = fixture::open(games);
        now.vote(FOUR, VoteKind::WouldTry, false, false, None)
            .unwrap();
        app.gamepalate = Some(Arc::clone(&now));
        let _task = app.new_gamepalate(&now);
        send(
            &mut app,
            Message::GamePage(
                step,
                game_page::Message::Saved(String::new(), false, Ok(Some(old))),
            ),
        );

        let (_, page) = chain(&app).page().unwrap();
        assert_eq!(page.game().price.original_cents, 9900);
        assert!(page.game().vote.is_some());
    }

    #[tokio::test]
    async fn a_list_left_with_its_menu_open_comes_back_with_it_closed() {
        let (_dir, mut app) = app();
        open_likes(&mut app);
        to_list(&mut app, more_like::Message::OrderMenu(true));
        to_list(&mut app, more_like::Message::Submit);
        esc(&mut app);
        assert!(chain(&app).list().is_some());
        esc(&mut app);
        assert!(app.chain.is_none(), "one Esc is enough");
    }

    fn shot() -> window::Screenshot {
        window::Screenshot::new(vec![0; 16], Size::new(2, 2), 1.0)
    }

    fn picture() -> Option<image::Handle> {
        Some(image::Handle::from_rgba(1, 1, vec![0; 4]))
    }

    #[tokio::test]
    async fn l_twice_opens_one_list_even_while_the_picture_is_on_its_way() {
        let (_dir, mut app) = app();
        app.window = Some(window::Id::unique());
        let l = || Message::Votes(votes::Message::MoreLike);

        send(&mut app, l());
        let id = app.opening.as_ref().unwrap().id;
        send(&mut app, l());
        assert_eq!(app.opening.as_ref().unwrap().id, id, "asked once");
        send(&mut app, Message::OpeningShot(id, shot()));
        send(&mut app, l());
        assert_eq!(app.opening.as_ref().unwrap().id, id);
        send(&mut app, Message::OpeningBlurred(id, picture()));
        assert_eq!(chain(&app).depth(), 1);
        assert!(chain(&app).backdrop().is_some());

        send(&mut app, l());
        send(&mut app, Message::OpeningBlurred(id, picture()));
        assert_eq!(chain(&app).depth(), 1);
        assert!(app.opening.is_none());

        // From a page it is the list that has the keys after the first L
        to_list(&mut app, more_like::Message::Pick(TWO));
        let (step, _) = chain(&app).page().unwrap();
        for _ in 0..2 {
            send(
                &mut app,
                Message::GamePage(step, game_page::Message::MoreLike),
            );
        }
        assert_eq!(chain(&app).depth(), 3);
    }

    #[tokio::test]
    async fn a_picture_on_its_way_is_dropped_by_another_page_and_by_the_search() {
        for gone in [
            Message::Navigate(Page::Library),
            Message::Navigate(Page::Votes),
            Message::Search(search::Message::Toggle),
        ] {
            let (_dir, mut app) = app();
            app.window = Some(window::Id::unique());
            send(&mut app, Message::Votes(votes::Message::MoreLike));
            let id = app.opening.as_ref().unwrap().id;
            send(&mut app, gone);
            send(&mut app, Message::OpeningBlurred(id, picture()));
            assert!(app.chain.is_none());
        }
    }

    #[tokio::test]
    async fn a_resized_window_drops_the_picture_and_keeps_the_steps() {
        let (_dir, mut app) = app();
        app.window = Some(window::Id::unique());
        let resized = || Message::Resized(Size::new(1200.0, 700.0));
        send(&mut app, Message::Votes(votes::Message::MoreLike));
        let id = app.opening.as_ref().unwrap().id;
        send(&mut app, resized());
        send(&mut app, Message::OpeningBlurred(id, picture()));
        assert!(chain(&app).backdrop().is_none(), "it no longer fits");

        esc(&mut app);
        send(&mut app, Message::Votes(votes::Message::MoreLike));
        let id = app.opening.as_ref().unwrap().id;
        send(&mut app, Message::OpeningBlurred(id, picture()));
        to_list(&mut app, more_like::Message::Pick(TWO));
        assert!(chain(&app).backdrop().is_some(), "one for the whole chain");
        send(&mut app, resized());
        assert!(chain(&app).backdrop().is_none());
        assert_eq!(chain(&app).depth(), 2);
        esc(&mut app);
        assert!(chain(&app).list().is_some());
    }

    #[tokio::test]
    async fn a_game_out_of_the_catalog_opens_nothing_and_is_skipped_on_the_way_back() {
        let (_dir, mut app) = app();
        let _task = app.start_over(Over::MoreLike(AppId(99)), None);
        assert!(app.chain.is_none());

        open_likes(&mut app);
        to_list(&mut app, more_like::Message::Pick(AppId(99)));
        assert_eq!(chain(&app).depth(), 1);

        to_list(&mut app, more_like::Message::Pick(FOUR));
        to_page(&mut app, game_page::Message::MoreLike);
        let without = fixture::games().into_iter().take(3).collect();
        let (_other, without) = fixture::open(without);
        app.gamepalate = Some(Arc::clone(&without));
        let _task = app.new_gamepalate(&without);
        assert_eq!(chain(&app).depth(), 3);
        esc(&mut app);
        assert_eq!(chain(&app).depth(), 1, "the page of game 4 is gone");
        assert!(chain(&app).list().is_some());
    }

    #[tokio::test]
    async fn a_new_facade_keeps_every_list_of_the_chain() {
        let (dir, mut app) = app();
        open_likes(&mut app);
        to_list(&mut app, more_like::Message::Down);
        let before = chain(&app).list().unwrap().1.state();
        to_list(&mut app, more_like::Message::Submit);

        let again = Arc::new(Gamepalate::open(Some(dir.path().to_path_buf())).unwrap());
        app.gamepalate = Some(Arc::clone(&again));
        let _task = app.new_gamepalate(&again);
        esc(&mut app);

        assert_eq!(chain(&app).list().unwrap().1.state(), before);
    }

    #[tokio::test]
    async fn two_games_opened_in_circle_come_all_back_and_keep_few_covers() {
        let (_dir, mut app) = app();
        send(&mut app, Message::Search(search::Message::Pick(ONE)));
        for _ in 0..10 {
            for id in [TWO, ONE] {
                to_page(&mut app, game_page::Message::MoreLike);
                to_list(&mut app, more_like::Message::Pick(id));
            }
        }
        assert_eq!(chain(&app).depth(), 41);
        let covers = chain(&app).kept_covers();
        assert_eq!(covers.len(), 20);
        assert!(covers[..19].iter().all(|&kept| kept == 0));

        for left in (1..41).rev() {
            esc(&mut app);
            assert_eq!(chain(&app).depth(), left);
        }
        assert_eq!(page_id(&app), Some(ONE));
        esc(&mut app);
        assert!(app.chain.is_none());
    }

    #[tokio::test]
    async fn the_page_under_a_chain_plays_nothing_until_it_is_over() {
        let (_dir, mut app) = app();
        assert!(!votes(&app).is_covered());
        open_likes(&mut app);
        assert!(votes(&app).is_covered());
        to_list(&mut app, more_like::Message::Pick(TWO));
        assert!(votes(&app).is_covered());
        assert!(!chain(&app).page().unwrap().1.is_covered());
        send(&mut app, Message::Search(search::Message::Toggle));
        assert!(chain(&app).page().unwrap().1.is_covered());
        send(&mut app, Message::Search(search::Message::Toggle));
        esc(&mut app);
        esc(&mut app);
        assert!(!votes(&app).is_covered());
    }

    #[tokio::test]
    async fn an_open_panel_keeps_l_for_itself() {
        let (_dir, mut app) = app();
        send(&mut app, Message::Votes(votes::Message::ToggleFilters));
        send(&mut app, Message::Votes(votes::Message::MoreLike));
        assert!(app.chain.is_none());
        send(&mut app, Message::Votes(votes::Message::CloseFilters));
        send(&mut app, Message::Votes(votes::Message::Save));
        send(&mut app, Message::Votes(votes::Message::MoreLike));
        assert!(app.chain.is_none());

        let _task = app.open(Page::Refine);
        send(
            &mut app,
            Message::Refine(refine::Message::Mode(RefineMode::Buy)),
        );
        send(&mut app, Message::Refine(refine::Message::ToggleFilters));
        send(&mut app, Message::Refine(refine::Message::MoreLike));
        assert!(app.chain.is_none());
        send(&mut app, Message::Refine(refine::Message::CloseFilters));
        let selected = match &app.screen {
            Screen::Refine(refine) => refine.selected(),
            _ => None,
        };
        assert!(selected.is_some());
        send(&mut app, Message::Refine(refine::Message::MoreLike));
        assert_eq!(label(&app), "Refine");
        esc(&mut app);
        match &app.screen {
            Screen::Refine(refine) => assert_eq!(refine.selected(), selected),
            _ => panic!("Refine is not on the screen"),
        }
    }

    #[tokio::test]
    async fn the_similar_game_of_discover_opens_its_page_and_goes_back() {
        let (_dir, mut app) = app();
        let _task = app.open(Page::Discover);
        send(
            &mut app,
            Message::Discover(discover::Message::OpenSimilar(TWO)),
        );
        assert_eq!(
            (page_id(&app), label(&app).as_str()),
            (Some(TWO), "Discover")
        );
        esc(&mut app);
        assert!(app.chain.is_none());
        assert_eq!(app.page(), Some(Page::Discover));
    }

    #[tokio::test]
    async fn l_in_discover_is_for_the_released_games() {
        let mut games = fixture::games();
        // Neither voted nor in the Library or the wishlist
        games.push(Game {
            id: AppId(5),
            ..games[0].clone()
        });
        let (_dir, mut app) = app_with(games);
        let _task = app.open(Page::Discover);
        let l = || Message::Discover(discover::Message::MoreLike);
        send(&mut app, l());
        assert!(app.chain.is_none(), "no game yet");
        let shown = match &mut app.screen {
            Screen::Discover(screen) => {
                screen.fill();
                screen.shown()
            }
            _ => None,
        };
        assert!(shown.is_some());

        send(
            &mut app,
            Message::Discover(discover::Message::ToggleFilters),
        );
        send(&mut app, l());
        assert!(app.chain.is_none(), "the panel has the keys");
        send(&mut app, Message::Discover(discover::Message::CloseFilters));
        send(&mut app, l());
        assert_eq!(label(&app), "Discover");
        esc(&mut app);
        match &app.screen {
            Screen::Discover(screen) => assert_eq!(screen.shown(), shown),
            _ => panic!("Discover is not on the screen"),
        }

        send(
            &mut app,
            Message::Discover(discover::Message::Side(Side::Upcoming)),
        );
        send(&mut app, l());
        assert!(app.chain.is_none(), "an upcoming game has no list");
    }
}
