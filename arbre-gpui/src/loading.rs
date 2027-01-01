//! Splash screen statique pendant la lecture de la base SQLite.
//!
//! La fenêtre est ouverte avant `Tree::load` : le logo reste affiché pendant
//! le chargement, puis l'application existante prend sa place dans la même
//! fenêtre. Aucun texte ni indicateur de progression factice n'est affiché.

use std::sync::Arc;

use anyhow::Result;
use gpui::{
    App, AppContext, Bounds, Context, Div, Entity, Image, ImageFormat, Render, TaskExt,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, rgb, size,
};
use gpui_platform::application;

use crate::{
    portable,
    startup::{StartupResult, load_startup},
    ui::GenealogyApp,
};
pub use crate::startup::StartupRequest;

const BG: u32 = 0x2a1a24;

/// Ouvre immédiatement le splash screen, puis charge la base sans bloquer
/// le thread d'interface GPUI.
pub fn run(request: StartupRequest) -> Result<()> {
    application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        crate::ui::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(860.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Maximized(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Arbre généalogique".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                window.on_next_frame(|window, cx| window.bounds_changed(cx));
                cx.new(move |cx| {
                    let startup = cx.new(|cx| StartupApp::new(window, cx, request));
                    gpui_component::Root::new(startup, window, cx)
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}

struct StartupApp {
    main: Option<Entity<GenealogyApp>>,
}

impl StartupApp {
    fn new(window: &mut Window, cx: &mut Context<Self>, request: StartupRequest) -> Self {
        let mut app = Self { main: None };
        app.load(request, window, cx);
        app
    }

    fn load(&mut self, request: StartupRequest, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_startup(request) })
                .await;
            match result {
                Ok(result) => {
                    let _ = this.update_in(cx, |app, window, cx| {
                        app.finish(result, window, cx);
                    });
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    let _ = this.update_in(cx, |_, window, _| window.remove_window());
                    if portable::show_error(&message) {
                        std::process::exit(1);
                    }
                    portable::close_own_console();
                }
            }
        })
        .detach();
    }

    fn finish(
        &mut self,
        result: StartupResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.main.is_some() {
            return;
        }
        portable::close_own_console();
        let StartupResult {
            tree,
            database,
            root,
            error,
            config,
            view,
        } = result;
        let main = cx.new(move |cx| {
            let mut app = GenealogyApp::new(window, cx, tree, database, root, config);
            if let Some(error) = error {
                app.set_status_error(error);
            }
            app
        });
        if let Some(view) = view {
            main.update(cx, |app, cx| app.show_view(view, cx));
        }
        self.main = Some(main);
        cx.notify();
    }

    fn splash_screen(&self) -> Div {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(BG))
            .child(
                img(Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../assets/logo-ui.png").to_vec(),
                )))
                .w(px(120.))
                .h(px(120.)),
            )
    }
}

impl Render for StartupApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(main) = self.main.clone() {
            return main.into_any_element();
        }
        self.splash_screen().into_any_element()
    }
}
