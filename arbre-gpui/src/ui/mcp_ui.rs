//! UI d'autorisation des agents MCP (phases 2 et 2b) : poller qui surveille
//! la file de demandes, modale « Autoriser l'agent », transmission de la
//! décision.
//!
//! Phase 2b : un agent détenteur d'un droit permanent (mcp::droits) écrit
//! sans modale. Un agent inconnu dépose une demande dans `mcp::approbation`
//! puis attend la décision (180 s max). Ce module la retire de la file,
//! l'affiche en modale et renvoie la décision par le canal de la demande.
//! Une demande dont l'appelant a abandonné (délai dépassé) est détectée via
//! `is_closed()`.

use std::time::Duration;

use gpui::{Context, Div, div, prelude::*, px, rgb};

use crate::mcp::approbation;
use crate::ui::GenealogyApp;
use crate::ui::theme;

impl GenealogyApp {
    /// Lance le poller qui surveille la file d'approbation MCP (500 ms),
    /// sur le pattern du poller de progression Filae.
    pub(super) fn mcp_poller_demarrer(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let vivant = this
                    .update(cx, |app, cx| {
                        // Une demande affichée dont l'appelant a abandonné
                        // (délai dépassé) est retirée de la modale.
                        if let Some(demande) = &app.mcp_demande
                            && demande.reponse.is_closed()
                        {
                            app.mcp_demande = None;
                            app.set_status_info("Demande MCP expirée ou annulée");
                        }
                        if app.mcp_demande.is_none()
                            && let Some(demande) = approbation::prochaine()
                        {
                            app.set_status_info(format!(
                                "Autorisation demandée par l'agent « {} »",
                                demande.agent
                            ));
                            app.mcp_demande = Some(demande);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !vivant {
                    break;
                }
            }
        })
        .detach();
    }

    /// Transmet la décision de l'utilisateur au fil MCP demandeur.
    pub(super) fn mcp_decider(&mut self, approuve: bool, cx: &mut Context<Self>) {
        if let Some(demande) = self.mcp_demande.take() {
            let _ = demande.reponse.send(approuve);
            if approuve {
                self.set_status_info(format!(
                    "Agent « {} » autorisé — droit révocable dans l'onglet Agents",
                    demande.agent
                ));
            } else {
                self.set_status_info(format!("Agent « {} » refusé", demande.agent));
            }
            cx.notify();
        }
    }

    /// Modale d'autorisation : agent demandeur, opération en attente et
    /// portée du droit permanent accordé.
    pub(super) fn mcp_approbation_overlay(&self, cx: &mut Context<Self>) -> Div {
        let Some(demande) = &self.mcp_demande else {
            return div();
        };
        let carte = theme::card()
            .w(px(660.))
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(theme::section_title("Autoriser un agent à écrire"))
                    .child(theme::pill(
                        format!("demande #{}", demande.id),
                        rgb(theme::ACCENT),
                    )),
            )
            .child(
                div()
                    .text_sm()
                    .child(format!("Agent demandeur : « {} »", demande.agent)),
            )
            .child(
                div()
                    .text_sm()
                    .child(format!("Opération en attente ({}) :", demande.outil)),
            )
            .child(
                div()
                    .text_sm()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(theme::BAR))
                    .child(demande.resume.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(
                        "En autorisant, cet agent pourra écrire sans nouvelle demande \
                         (outils d'écriture MCP : base et jobs Filae asynchrones). \
                         Droit révocable à tout moment dans l'onglet « Agents ». \
                         Chaque écriture reste verrouillée et journalisée, au plus une sauvegarde par heure. \
                         Sans décision sous 180 s, la demande est refusée.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        theme::button("mcp-refuser", "Refuser", false).on_click(
                            cx.listener(|this, _, _, cx| this.mcp_decider(false, cx)),
                        ),
                    )
                    .child(
                        theme::button("mcp-autoriser", "Autoriser", true).on_click(
                            cx.listener(|this, _, _, cx| this.mcp_decider(true, cx)),
                        ),
                    ),
            );
        overlay_backdrop(carte)
    }
}

/// Fond assombri plein écran centrant la carte (même pattern que les autres
/// overlays de l'application).
fn overlay_backdrop(carte: Div) -> Div {
    div()
        .size_full()
        .absolute()
        .top_0()
        .left_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(theme::BAR).opacity(0.75))
        .occlude()
        .child(carte)
}
