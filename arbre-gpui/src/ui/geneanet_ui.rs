//! Geneanet view: login via standard form (browser User-Agent), session actions,
//! and quick checks of the online tree, exports, indices and media deposits.

use std::sync::{Arc, Mutex, PoisonError};

use gpui::{Context, Div, Entity, Stateful, Window, div, prelude::*, px, rgb};
use gpui_component::input::{Input, InputState};

use super::{GenealogyApp, theme};
use crate::geneanet::{Client, DEFAULT_BROWSER_USER_AGENT, Failure};

pub(super) struct GeneanetUi {
    client: Arc<Mutex<Client>>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    signed_in: bool,
    busy: Option<&'static str>,
    message: Option<(String, bool)>,
    preview: Option<(String, String)>,
}

impl GeneanetUi {
    pub fn new(window: &mut Window, cx: &mut Context<GenealogyApp>) -> Self {
        let client = Client::new();
        let saved_login = client.remembered_login().unwrap_or_default();
        let username = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Identifiant Geneanet");
            if !saved_login.is_empty() {
                input.set_value(saved_login, window, cx);
            }
            input
        });
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Mot de passe Geneanet")
                .masked(true)
        });
        Self {
            client: Arc::new(Mutex::new(client)),
            username,
            password,
            signed_in: false,
            busy: None,
            message: None,
            preview: None,
        }
    }
}

impl GenealogyApp {
    fn geneanet_tell(&mut self, text: impl Into<String>, is_error: bool) {
        self.geneanet.message = Some((text.into(), is_error));
    }

    fn geneanet_run<T: Send + 'static>(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Client) -> Result<T, Failure> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, Failure>, &mut Context<Self>) + 'static,
    ) {
        if self.geneanet.busy.is_some() {
            return;
        }
        self.geneanet.busy = Some(label);
        self.geneanet.message = None;
        let client = Arc::clone(&self.geneanet.client);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut guard = client.lock().unwrap_or_else(PoisonError::into_inner);
                    work(&mut guard)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.geneanet.busy = None;
                done(this, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn geneanet_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let username = self.geneanet.username.read(cx).value().trim().to_string();
        let password = self.geneanet.password.read(cx).value().to_string();
        if username.is_empty() || password.is_empty() {
            self.geneanet_tell("Indiquez votre identifiant et votre mot de passe.", true);
            cx.notify();
            return;
        }
        self.geneanet
            .password
            .update(cx, |input, cx| input.set_value("", window, cx));
        let user_for_store = username.clone();
        self.geneanet_run(
            "Connexion à Geneanet…",
            cx,
            move |client| {
                client.login(&username, &password)?;
                client.remember_login(Some(&user_for_store));
                Ok(())
            },
            |this, result, _| match result {
                Ok(()) => {
                    this.geneanet.signed_in = true;
                    this.geneanet_tell("Connecté à Geneanet.", false);
                }
                Err(Failure::SignedOut) => {
                    this.geneanet.signed_in = false;
                    this.geneanet_tell("Identifiant ou mot de passe refusé par Geneanet.", true);
                }
                Err(err) => {
                    this.geneanet.signed_in = false;
                    this.geneanet_tell(err.to_string(), true);
                }
            },
        );
    }

    fn geneanet_sign_out(&mut self, cx: &mut Context<Self>) {
        self.geneanet.signed_in = false;
        self.geneanet.preview = None;
        self.geneanet_tell("Session Geneanet fermée.", false);
        cx.notify();
    }

    fn geneanet_fetch(&mut self, title: &'static str, kind: &'static str, cx: &mut Context<Self>) {
        self.geneanet_run(
            title,
            cx,
            move |client| match kind {
                "tree" => client.fetch_my_tree(),
                "export" => client.fetch_export_page(),
                "indices" => client.fetch_indices_page(),
                "media" => client.fetch_media_deposits_page(),
                _ => Err(Failure::Other("Action Geneanet inconnue.".to_string())),
            },
            move |this, result, _| match result {
                Ok(html) => {
                    let count = html.len();
                    let summary = format!(
                        "Page chargée ({count} octets). Ouverture complète dans le navigateur recommandée pour les actions de remplacement ou de téléchargement massif."
                    );
                    this.geneanet.preview = Some((title.to_string(), summary));
                    this.geneanet_tell(format!("{title} — OK."), false);
                }
                Err(Failure::SignedOut) => {
                    this.geneanet.signed_in = false;
                    this.geneanet_tell(Failure::SignedOut.to_string(), true);
                }
                Err(err) => this.geneanet_tell(err.to_string(), true),
            },
        );
    }

    fn geneanet_button(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let btn = div()
            .id(id)
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_size(px(13.))
            .child(label);
        if enabled {
            btn.bg(rgb(theme::SURFACE_HOVER))
                .text_color(rgb(theme::TEXT))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme::ACCENT_SOFT)))
                .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        } else {
            btn.bg(rgb(theme::SURFACE)).text_color(rgb(theme::MUTED))
        }
    }

    pub(super) fn geneanet_view(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.geneanet.busy;
        let can_act = busy.is_none();

        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(24.))
            .max_w(px(760.))
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT))
                    .child("Connecteur Geneanet"),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(theme::MUTED))
                    .child("Connexion directe par formulaire TLS avec User-Agent navigateur (mot de passe jamais conservé en clair ; identifiant mémorisé dans le coffre-fort Windows). Arrêt immédiat en cas de captcha ou HTTP 429."),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme::MUTED))
                    .child(format!("User-Agent : {DEFAULT_BROWSER_USER_AGENT}")),
            );

        // Credentials / session bar
        let auth_box = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().child(Input::new(&self.geneanet.username)))
                    .child(div().flex_1().child(Input::new(&self.geneanet.password))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(self.geneanet_button(
                        "geneanet-sign-in",
                        if self.geneanet.signed_in {
                            "Reconnecter"
                        } else {
                            "Se connecter"
                        },
                        can_act,
                        |this, window, cx| this.geneanet_sign_in(window, cx),
                        cx,
                    ))
                    .child(self.geneanet_button(
                        "geneanet-sign-out",
                        "Déconnecter",
                        can_act && self.geneanet.signed_in,
                        |this, _, cx| this.geneanet_sign_out(cx),
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if self.geneanet.signed_in {
                                rgb(theme::SUCCESS)
                            } else {
                                rgb(theme::MUTED)
                            })
                            .child(if let Some(label) = busy {
                                label
                            } else if self.geneanet.signed_in {
                                "Connecté"
                            } else {
                                "Non connecté"
                            }),
                    ),
            );
        panel = panel.child(auth_box);

        // Actions
        let actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(8.))
            .child(self.geneanet_button(
                "geneanet-check-tree",
                "Vérifier mon arbre",
                can_act && self.geneanet.signed_in,
                |this, _, cx| this.geneanet_fetch("Mon arbre Geneanet", "tree", cx),
                cx,
            ))
            .child(self.geneanet_button(
                "geneanet-check-export",
                "Page d’export",
                can_act && self.geneanet.signed_in,
                |this, _, cx| this.geneanet_fetch("Exports et sauvegardes", "export", cx),
                cx,
            ))
            .child(self.geneanet_button(
                "geneanet-check-indices",
                "Indices",
                can_act && self.geneanet.signed_in,
                |this, _, cx| this.geneanet_fetch("Indices Geneanet", "indices", cx),
                cx,
            ))
            .child(self.geneanet_button(
                "geneanet-check-media",
                "Mes documents",
                can_act && self.geneanet.signed_in,
                |this, _, cx| this.geneanet_fetch("Mes documents", "media", cx),
                cx,
            ));
        panel = panel.child(actions);

        if let Some((text, is_error)) = &self.geneanet.message {
            panel = panel.child(
                div()
                    .p(px(10.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if *is_error {
                        rgb(theme::DANGER)
                    } else {
                        rgb(theme::BORDER)
                    })
                    .bg(rgb(theme::SURFACE_HOVER))
                    .text_size(px(13.))
                    .text_color(if *is_error {
                        rgb(theme::DANGER)
                    } else {
                        rgb(theme::TEXT)
                    })
                    .child(text.clone()),
            );
        }

        if let Some((title, summary)) = &self.geneanet.preview {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(14.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(theme::SURFACE))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(theme::MUTED))
                            .child(summary.clone()),
                    ),
            );
        }

        panel
    }
}
