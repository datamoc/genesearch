use gpui::{Context, Div, div, prelude::*, px, rgb};
use gpui_component::input::Input;

use super::{GENEANET, Pending, SendTarget, years_text};
use crate::{
    filae::{self, Sheet},
    model::PersonId,
    ui::{GenealogyApp, theme},
};

impl GenealogyApp {
    pub(in crate::ui) fn filae_view(&self, person: PersonId, cx: &mut Context<Self>) -> Div {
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
            .child(self.filae_link_card(person, link, cx))
            .when(state.signed_in, |view| view.child(self.filae_sync_card(cx)))
            .when(state.signed_in, |view| {
                view.child(self.filae_match_card(cx))
            })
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

    pub(super) fn filae_sign_in_card(&self, cx: &mut Context<Self>) -> Div {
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

    pub(super) fn filae_link_card(
        &self,
        person: PersonId,
        link: Option<String>,
        cx: &mut Context<Self>,
    ) -> Div {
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
            .when(linked && ready, |card| {
                card.child(
                    theme::button("filae-unlink", "Délier", false)
                        .on_click(cx.listener(move |this, _, _, cx| this.filae_unlink(person, cx))),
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

    pub(super) fn filae_sync_card(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.filae.busy.is_none() && self.database_path.is_some();
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Synchronisation"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(ready, |row| {
                        row.child(
                            theme::button("filae-sync-tree", "Comparer les fiches reliées", false)
                                .on_click(cx.listener(|this, _, _, cx| this.filae_sync_tree(cx))),
                        )
                        .child(
                            theme::button("filae-sync-docs", "Télécharger les documents", false)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.filae_sync_documents(cx)),
                                ),
                        )
                        .child(
                            theme::button(
                                "filae-forcer",
                                "Forcer (ignorer les 7 jours)",
                                self.filae.forcer,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filae.forcer = !this.filae.forcer;
                                cx.notify();
                            })),
                        )
                    }),
            )
            .children(
                self.filae
                    .progress
                    .as_ref()
                    .filter(|_| self.filae.progress_owner == Some("sync"))
                    .map(|text| {
                if self.filae.busy.is_some() {
                    // Lot en cours : la progression vive, rafraîchie par le sondeur.
                    div().text_sm().text_color(rgb(theme::ACCENT)).child(text.clone())
                } else {
                    // Lot interrompu (erreur ou fermeture) : la progression
                    // persistée invite à relancer — les documents déjà traités
                    // sont ignorés par l'unicité.
                    div()
                        .text_sm()
                        .text_color(rgb(theme::WARNING))
                        .child(format!(
                            "Dernière progression (interrompue) : {text} — relancez pour reprendre, les documents déjà traités sont ignorés."
                        ))
                }
            }))
            .children(
                self.filae
                    .last_sync
                    .as_ref()
                    .map(|summary| div().text_sm().child(summary.clone())),
            )
            .child(theme::hint(
                "Les documents sont téléchargés dans travail/sources/filae, à raison d’un toutes les 10 secondes. Une image déjà en base n’est pas retéléchargée ; les personnes nées après 1900 sans décès prouvé (niveau A) ou peut-être vivantes sont écartées.",
            ))
    }

    /// Appariement en masse : énumération de l'arbre en ligne, propositions
    /// de liens validées par l'utilisateur (rien n'est écrit avant son clic).
    pub(super) fn filae_match_card(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.filae.busy.is_none() && self.database_path.is_some();
        let report = self.filae.match_report.as_ref();
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Appariement avec l’arbre Filae"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(ready, |row| {
                        row.child(
                            theme::button("filae-match", "Rechercher des liens possibles", false)
                                .on_click(cx.listener(|this, _, _, cx| this.filae_match(cx))),
                        )
                    }),
            )
            .children(
                self.filae
                    .progress
                    .as_ref()
                    .filter(|_| self.filae.progress_owner == Some("match"))
                    .map(|text| {
                        div()
                            .text_sm()
                            .text_color(rgb(theme::ACCENT))
                            .child(text.clone())
                    }),
            )
            .children(report.map(|report| {
                let sure = report.sure();
                let total = report.proposals.len();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().child(format!(
                        "{total} propositions (dont {sure} sûres), {} ambiguës, {} conflits (doublons de la base), {} écartées (vie privée), {} déjà reliées.",
                        report.ambiguous,
                        report.conflicts,
                        report.skipped_private,
                        report.already_linked
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .when(ready && sure > 0, |row| {
                                row.child(
                                    theme::button(
                                        "filae-link-sure",
                                        format!("Relier les {sure} sûres"),
                                        false,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filae_link_proposals(true, cx);
                                    })),
                                )
                            })
                            .when(ready && total > sure, |row| {
                                row.child(
                                    theme::button(
                                        "filae-link-all",
                                        format!("Relier les {total} propositions"),
                                        false,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filae_link_proposals(false, cx);
                                    })),
                                )
                            })
                            .when(ready, |row| {
                                row.child(
                                    theme::button("filae-match-clear", "Ignorer", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.filae.match_report = None;
                                            cx.notify();
                                        }),
                                    ),
                                )
                            }),
                    )
                    .children((total > 0).then(|| {
                        div().text_sm().child(format!(
                            "Aperçu des {} premières propositions (années base / Filae) :",
                            total.min(20)
                        ))
                    }))
                    .children(report.proposals.iter().take(20).map(|proposal| {
                        let local = years_text(
                            proposal.local_years.0.map(i64::from),
                            proposal.local_years.1.map(i64::from),
                        );
                        let remote = years_text(proposal.remote_years.0, proposal.remote_years.1);
                        let hint = proposal.spouse_hint.as_deref().map_or(String::new(), |spouse| {
                            format!(" · conjoint Filae : {spouse}")
                        });
                        div().text_sm().child(format!(
                            "#{} {} ({local}) ↔ {} ({remote}){}{hint}",
                            proposal.person,
                            proposal.local_name,
                            proposal.remote_name,
                            if proposal.sure { " · sûr" } else { "" },
                        ))
                    }))
            }))
            .child(theme::hint(
                "L’énumération lit la liste des personnes de l’arbre en ligne (une requête par seconde) ; les personnes vivantes, privées ou nées après 1900 sans décès déclaré sont écartées aussitôt, jamais stockées (côté base, il faut un décès prouvé niveau A). Seuls les appariements uniques sont proposés. Rien n’est écrit dans la base avant votre clic sur « Relier », avec sauvegarde préalable.",
            ))
    }

    pub(super) fn filae_lines(
        &self,
        person: PersonId,
        sheet: &Sheet,
        cx: &mut Context<Self>,
    ) -> Div {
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
                let (to_site, to_base, to_doc) = (line.clone(), line.clone(), line.clone());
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
                    .when(idle && line.remote.is_some(), |row| {
                        row.child(
                            theme::button(format!("filae-doc-{index}"), "Document → Filae", false)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.filae_pick_document(
                                        window,
                                        cx,
                                        SendTarget::Line(Box::new(to_doc.clone())),
                                    );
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

    pub(super) fn filae_relatives(
        &self,
        person: PersonId,
        sheet: &Sheet,
        cx: &mut Context<Self>,
    ) -> Div {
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
                    theme::button("filae-confirm-doc", "Envoyer avec un document…", false)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filae_pick_document(window, cx, SendTarget::Pending);
                        })),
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
