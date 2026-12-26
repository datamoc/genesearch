//! Filae view: sign-in, one sheet beside the local person, copies on demand.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use gpui::{ClipboardItem, Context, Div, Entity, Window, div, prelude::*, px, rgb};
use gpui_component::input::{Input, InputState};

use super::{GenealogyApp, theme};
use crate::{
    filae::{self, Change, Client, Failure, Line, Sheet},
    model::PersonId,
};

const GENEANET: &str = "https://www.geneanet.org/";

struct Pending {
    line: Line,
    change: Change,
}

pub(super) struct FilaeUi {
    client: Arc<Mutex<Client>>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    signed_in: bool,
    /// The kept session is tried once, when the view is first used.
    resumed: bool,
    busy: Option<&'static str>,
    links: HashMap<PersonId, String>,
    sheet: Option<(PersonId, Sheet)>,
    pending: Option<Pending>,
    message: Option<(String, bool)>,
}

impl FilaeUi {
    pub fn new(
        database: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<GenealogyApp>,
    ) -> Self {
        Self {
            client: Arc::new(Mutex::new(Client::new())),
            email: cx.new(|cx| InputState::new(window, cx).placeholder("Adresse e-mail Filae")),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Mot de passe Filae")
                    .masked(true)
            }),
            signed_in: false,
            resumed: false,
            busy: None,
            links: database.map(links).unwrap_or_default(),
            sheet: None,
            pending: None,
            message: None,
        }
    }

    /// Another database, or the same one read again.
    pub fn database_loaded(&mut self, database: &Path) {
        self.links = links(database);
        self.pending = None;
    }
}

fn links(database: &Path) -> HashMap<PersonId, String> {
    filae::load_links(database).unwrap_or_default()
}

impl GenealogyApp {
    fn filae_tell(&mut self, text: impl Into<String>, is_error: bool) {
        self.filae.message = Some((text.into(), is_error));
    }

    /// Runs one demand in the background; a second one waits for its end.
    fn filae_run<T: Send + 'static>(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce(&mut Client) -> Result<T, Failure> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.filae.busy.is_some() {
            return;
        }
        self.filae.busy = Some(label);
        self.filae.message = None;
        let client = Arc::clone(&self.filae.client);
        cx.spawn(async move |this, cx| {
            let (result, signed_in) = cx
                .background_executor()
                .spawn(async move {
                    let mut client = client.lock().unwrap_or_else(PoisonError::into_inner);
                    let result = job(&mut client);
                    (result, client.signed_in())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.filae.busy = None;
                app.filae.signed_in = signed_in;
                match result {
                    Ok(value) => done(app, value, cx),
                    Err(error) => app.filae_tell(error.to_string(), true),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the session kept by Windows, the first time the view is shown.
    pub(super) fn filae_shown(&mut self, cx: &mut Context<Self>) {
        if self.filae.resumed {
            return;
        }
        self.filae.resumed = true;
        self.filae_run(
            "Reprise de la session…",
            cx,
            |client| client.resume(),
            |_, _, _| {},
        );
    }

    fn filae_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.filae.email.read(cx).value().to_string();
        let password = self.filae.password.read(cx).value().to_string();
        if email.trim().is_empty() || password.is_empty() {
            self.filae_tell("Saisissez votre adresse et votre mot de passe.", true);
            cx.notify();
            return;
        }
        self.filae
            .password
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.filae_run(
            "Connexion à Filae…",
            cx,
            move |client| client.sign_in(&email, &password),
            |app, (), _| app.filae_tell("Connecté à Filae.", false),
        );
    }

    fn filae_sign_out(&mut self, cx: &mut Context<Self>) {
        self.filae.sheet = None;
        self.filae.pending = None;
        self.filae_run(
            "Déconnexion…",
            cx,
            |client| {
                client.sign_out();
                Ok(())
            },
            |_, (), _| {},
        );
    }

    fn filae_read(&mut self, cx: &mut Context<Self>) {
        let person = self.current_id;
        let Some(id) = self.filae.links.get(&person).cloned() else {
            return;
        };
        self.filae.pending = None;
        self.filae_run(
            "Lecture de la fiche…",
            cx,
            move |client| filae::read_sheet(client, &id),
            move |app, sheet, _| app.filae.sheet = Some((person, sheet)),
        );
    }

    fn filae_link(&mut self, person: PersonId, id: &str, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        match filae::save_link(&database, person, id) {
            Ok(()) => {
                self.disk_state = crate::services::disk_state(&database);
                self.filae.links.insert(person, id.to_string());
                self.filae.sheet = self
                    .filae
                    .sheet
                    .take()
                    .filter(|(shown, _)| *shown != person);
                self.filae_tell(format!("Fiche Filae reliée au n° {person}."), false);
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    fn filae_paste_link(&mut self, cx: &mut Context<Self>) {
        let id = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .and_then(|text| filae::sheet_id(&text));
        match id {
            Some(id) => self.filae_link(self.current_id, &id, cx),
            None => {
                self.filae_tell(
                    "Copiez d’abord l’adresse de la fiche de cette personne sur Filae.",
                    true,
                );
                cx.notify();
            }
        }
    }

    /// First click: shows what would be sent. Nothing leaves before the second.
    fn filae_prepare(&mut self, line: &Line, cx: &mut Context<Self>) {
        let Some((person, sheet)) = &self.filae.sheet else {
            return;
        };
        let prepared = if filae::may_be_sent(&self.tree, *person) {
            filae::prepare_change(sheet, line)
        } else {
            Err(anyhow::anyhow!(
                "Cette personne est née depuis 1900 ou peut être vivante : rien n’est envoyé à Filae."
            ))
        };
        match prepared {
            Ok(change) => {
                self.filae.message = None;
                self.filae.pending = Some(Pending {
                    line: line.clone(),
                    change,
                });
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    fn filae_send(&mut self, cx: &mut Context<Self>) {
        let (Some((person, sheet)), Some(pending)) = (&self.filae.sheet, self.filae.pending.take())
        else {
            return;
        };
        let (person, id) = (*person, sheet.id.clone());
        let change = pending.change;
        self.filae_run(
            "Envoi à Filae…",
            cx,
            move |client| {
                filae::write_event(client, &change)?;
                // Read again: the site has the last word on what it kept.
                let sheet = filae::read_sheet(client, &id);
                Ok((change, sheet))
            },
            move |app, (change, sheet), _| {
                let logged = app.database_path.clone().map(|database| {
                    let result = filae::log_change(&database, person, pending.line.kind, &change);
                    app.disk_state = crate::services::disk_state(&database);
                    result
                });
                match sheet {
                    Ok(sheet) => {
                        let kept = sheet.events.iter().any(|event| {
                            event.kind == pending.line.kind
                                && filae::words(&event.date, &event.place) == change.after
                        });
                        app.filae.sheet = Some((person, sheet));
                        if kept {
                            app.filae_tell(
                                format!("Filae a enregistré : {}.", change.after),
                                false,
                            );
                        } else {
                            app.filae_tell(
                                "Envoyé, mais Filae affiche autre chose : vérifiez la fiche.",
                                true,
                            );
                        }
                    }
                    Err(error) => {
                        app.filae.sheet = None;
                        app.filae_tell(format!("Envoyé, mais relecture impossible. {error}"), true);
                    }
                }
                if let Some(Err(error)) = logged {
                    app.filae_tell(
                        format!("Envoyé à Filae, mais pas noté au journal : {error:#}"),
                        true,
                    );
                }
            },
        );
    }

    fn filae_copy_here(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(database), Some((person, sheet))) = (&self.database_path, &self.filae.sheet)
        else {
            return;
        };
        match filae::copy_to_database(database, *person, sheet, line) {
            Ok(()) => {
                self.reload_database(window, cx);
                self.status_message = None;
                self.filae_tell("Copié dans la base, au niveau B.", false);
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    fn filae_copy_text(&mut self, cx: &mut Context<Self>) {
        let id = self.current_id;
        let Some(person) = self.tree.person(id) else {
            return;
        };
        let mut lines = vec![person.full_name.clone()];
        lines.extend(self.tree.events(id).iter().map(|event| {
            format!(
                "{} : {}",
                event.kind,
                filae::words(
                    event.date.as_deref().unwrap_or_default(),
                    event.place.as_deref().unwrap_or_default()
                )
            )
        }));
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        self.filae_tell("Fiche copiée : collez-la dans Geneanet.", false);
        cx.notify();
    }

    pub(super) fn filae_view(&self, person: PersonId, cx: &mut Context<Self>) -> Div {
        let state = &self.filae;
        let name = self
            .tree
            .person(person)
            .map(|person| person.full_name.clone())
            .unwrap_or_default();
        let link = state.links.get(&person).cloned();
        let status = if let Some(busy) = state.busy {
            busy
        } else if state.signed_in {
            "Connecté."
        } else {
            "Non connecté."
        };
        let sheet = state
            .sheet
            .as_ref()
            .filter(|(shown, _)| *shown == person)
            .map(|(_, sheet)| sheet);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(theme::view_header(
                "Filae",
                format!("{name} · {status}"),
                [],
            ))
            .children(state.message.as_ref().map(|(text, is_error)| {
                theme::card()
                    .text_sm()
                    .text_color(rgb(if *is_error {
                        theme::WARNING
                    } else {
                        theme::SUCCESS
                    }))
                    .child(text.clone())
            }))
            .when(!state.signed_in && state.busy.is_none(), |view| {
                view.child(self.filae_sign_in_card(cx))
            })
            .child(self.filae_link_card(link, cx))
            .children(
                state
                    .pending
                    .as_ref()
                    .map(|pending| filae_pending_card(pending, cx)),
            )
            .children(sheet.map(|sheet| self.filae_lines(person, sheet, cx)))
            .children(sheet.map(|sheet| self.filae_relatives(person, sheet, cx)))
            .child(self.geneanet_card(person, cx))
    }

    fn filae_sign_in_card(&self, cx: &mut Context<Self>) -> Div {
        theme::card()
            .max_w(px(620.))
            .flex()
            .flex_col()
            .gap_3()
            .child(theme::section_title("Connexion"))
            .child(Input::new(&self.filae.email).aria_label("Adresse e-mail Filae"))
            .child(Input::new(&self.filae.password).aria_label("Mot de passe Filae"))
            .child(
                div().flex().child(
                    theme::button("filae-sign-in", "Se connecter", true).on_click(
                        cx.listener(|this, _, window, cx| this.filae_sign_in(window, cx)),
                    ),
                ),
            )
            .child(theme::hint(
                "Le mot de passe part directement chez Filae et n’est jamais gardé. Windows conserve seulement la session.",
            ))
            .child(theme::hint(
                "Les conditions de Filae prévoient un accès par navigateur. Au premier avertissement du site, le connecteur s’arrête.",
            ))
    }

    fn filae_link_card(&self, link: Option<String>, cx: &mut Context<Self>) -> Div {
        let ready = self.filae.signed_in && self.filae.busy.is_none();
        let linked = link.is_some();
        theme::card()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().text_sm().child(if linked {
                "Reliée à sa fiche Filae"
            } else {
                "Pas encore reliée à une fiche Filae"
            }))
            .when(linked && ready, |card| {
                card.child(
                    theme::button("filae-read", "Lire la fiche", true)
                        .on_click(cx.listener(|this, _, _, cx| this.filae_read(cx))),
                )
            })
            .when_some(link, |card, id| {
                card.child(
                    theme::button("filae-open", "Ouvrir dans le navigateur", false).on_click(
                        cx.listener(move |_, _, _, cx| cx.open_url(&filae::sheet_url(&id))),
                    ),
                )
            })
            .child(
                theme::button("filae-paste", "Coller l’adresse de la fiche", false)
                    .on_click(cx.listener(|this, _, _, cx| this.filae_paste_link(cx))),
            )
            .when(ready, |card| {
                card.child(
                    theme::button("filae-sign-out", "Se déconnecter", false)
                        .on_click(cx.listener(|this, _, _, cx| this.filae_sign_out(cx))),
                )
            })
    }

    fn filae_lines(&self, person: PersonId, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let idle = self.filae.busy.is_none();
        let rows = filae::compare(&self.tree, person, sheet)
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                let side = |title: &'static str, text: String| {
                    div()
                        .flex_1()
                        .min_w(px(200.))
                        .child(theme::overline(title))
                        .child(div().text_sm().child(text))
                };
                let local = line.local.as_ref().map_or("—".to_string(), |event| {
                    filae::words(&event.date, &event.place)
                });
                let remote = line.remote.as_ref().map_or("—".to_string(), |event| {
                    filae::words(&event.date, &event.place)
                });
                let differs = !line.agrees();
                let (to_site, to_base) = (line.clone(), line.clone());
                theme::card()
                    .p_3()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(90.)).text_sm().child(line.kind))
                    .child(side("BASE", local))
                    .child(side("FILAE", remote))
                    .when(!differs, |row| {
                        row.child(theme::pill("identique", rgb(theme::SUCCESS)))
                    })
                    .when(differs && idle && line.local.is_some(), |row| {
                        row.child(
                            theme::button(format!("filae-send-{index}"), "Base → Filae", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.filae_prepare(&to_site, cx);
                                })),
                        )
                    })
                    .when(differs && idle && line.remote.is_some(), |row| {
                        row.child(
                            theme::button(format!("filae-take-{index}"), "Filae → base", false)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.filae_copy_here(&to_base, window, cx);
                                })),
                        )
                    })
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title(format!(
                "Fiche Filae de {}",
                sheet.name
            )))
            .children(rows)
            .child(theme::hint(
                "Chaque copie est notée au journal avec l’ancienne valeur. Une valeur venue de Filae entre au niveau B : un arbre n’est pas un acte.",
            ))
    }

    fn filae_relatives(&self, person: PersonId, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let rows = sheet
            .relatives
            .iter()
            .map(|relative| {
                let linked = self
                    .filae
                    .links
                    .iter()
                    .find(|(_, id)| **id == relative.id)
                    .map(|(id, _)| *id);
                let proposed = filae::matching_relative(&self.tree, person, relative)
                    .filter(|other| linked.is_none() && !self.filae.links.contains_key(other));
                let year = |year: Option<i32>| year.map_or("?".to_string(), |y| y.to_string());
                let id = relative.id.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(format!(
                        "{} ({} – {})",
                        relative.name,
                        year(relative.birth),
                        year(relative.death)
                    ))
                    .when_some(linked, |row, other| {
                        row.child(
                            theme::button(
                                format!("filae-go-{}", relative.id),
                                format!("n° {other}"),
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.select_person(other, window, cx),
                            )),
                        )
                    })
                    .when_some(proposed, |row, other| {
                        row.child(
                            theme::button(
                                format!("filae-link-{}", relative.id),
                                format!("Relier au n° {other}"),
                                false,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.filae_link(other, &id, cx)),
                            ),
                        )
                    })
            })
            .collect::<Vec<_>>();
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Proches sur Filae"))
            .children(rows)
    }

    fn geneanet_card(&self, person: PersonId, cx: &mut Context<Self>) -> Div {
        let shareable = filae::may_be_sent(&self.tree, person);
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Geneanet"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(shareable, |row| {
                        row.child(
                            theme::button("geneanet-copy", "Copier la fiche", false)
                                .on_click(cx.listener(|this, _, _, cx| this.filae_copy_text(cx))),
                        )
                    })
                    .child(
                        theme::button("geneanet-open", "Ouvrir Geneanet", false)
                            .on_click(cx.listener(|_, _, _, cx| cx.open_url(GENEANET))),
                    ),
            )
            .child(theme::hint(
                "Geneanet réserve ses arbres aux navigateurs, par un contrôle anti-robot : l’échange passe par le presse-papiers, ou par Fichier › Importer un GEDCOM.",
            ))
    }
}

fn filae_pending_card(pending: &Pending, cx: &mut Context<GenealogyApp>) -> Div {
    theme::card()
        .border_color(rgb(theme::HIGHLIGHT))
        .flex()
        .flex_col()
        .gap_2()
        .child(theme::section_title(format!(
            "Modifier Filae : {}",
            pending.line.kind
        )))
        .child(
            div()
                .text_sm()
                .child(format!("Avant : {}", pending.change.before)),
        )
        .child(
            div()
                .text_sm()
                .child(format!("Après : {}", pending.change.after)),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    theme::button("filae-confirm", "Envoyer à Filae", true)
                        .on_click(cx.listener(|this, _, _, cx| this.filae_send(cx))),
                )
                .child(
                    theme::button("filae-cancel", "Annuler", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.filae.pending = None;
                            cx.notify();
                        },
                    )),
                ),
        )
}
