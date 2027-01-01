//! Onglet « Agents » (phase 2b) : droits d'écriture permanents des agents
//! (clients MCP par leur `clientInfo.name`, scripts Python par leur nom),
//! avec formulaire d'autorisation et révocation immédiate.
//!
//! Les droits sont lus à chaque affichage depuis le fichier
//! `<stem>.droits-agents.json` à côté de la base (module `mcp::droits`,
//! format partagé avec `scripts/droits_agents.py`). Toute écriture reste
//! soumise au verrou, à la sauvegarde horodatée et au research_log.

use gpui::{Context, Div, Window, div, prelude::*, px, rgb};
use gpui_component::input::Input;

use super::{GenealogyApp, theme};
use crate::mcp::droits;

/// Libellé lisible d'une portée.
fn libelle_portee(portee: &str) -> String {
    match portee {
        droits::PORTEE_SCRIPTS => "Scripts Python".to_string(),
        p if p.starts_with("mcp:") => format!("MCP : {}", &p[4..]),
        p => p.to_string(),
    }
}

impl GenealogyApp {
    /// Vue « Agents » : formulaire d'autorisation puis liste des droits.
    pub(super) fn agents_view(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(base) = self.database_path.clone() else {
            return div()
                .p_5()
                .child(theme::hint("Ouvrez une base pour gérer les agents."));
        };
        let agents = droits::liste(&base);

        let formulaire = theme::card()
            .w_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(theme::section_title("Autoriser un agent"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(320.))
                            .child(Input::new(&self.agent_nom)),
                    )
                    .child(
                        theme::button("agent-portee-mcp", "Outils MCP", self.agent_portee_mcp)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent_portee_mcp = !this.agent_portee_mcp;
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button(
                            "agent-portee-scripts",
                            "Scripts Python",
                            self.agent_portee_scripts,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.agent_portee_scripts = !this.agent_portee_scripts;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button("agent-autoriser", "Autoriser", true).on_click(
                            cx.listener(|this, _, window, cx| this.agent_autoriser(window, cx)),
                        ),
                    ),
            )
            .child(theme::hint(
                "Le nom doit correspondre au clientInfo.name du client MCP ou au nom du script \
                 Python (variable d'environnement ARBRE_AGENT). Les noms sont déclarés par les \
                 agents eux-mêmes : n'autorisez que des agents que vous avez vous-mêmes lancés.",
            ));

        let liste = if agents.is_empty() {
            div()
                .p_4()
                .child(theme::hint(
                    "Aucun agent autorisé. Un client MCP inconnu déclenchera une demande \
                     d'autorisation dans une modale à sa première écriture.",
                ))
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .children(agents.iter().map(|agent| {
                    let nom = agent.nom.clone();
                    let portees = agent
                        .portees
                        .iter()
                        .map(|p| libelle_portee(p))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let utilisation = agent
                        .derniere_utilisation
                        .as_deref()
                        .unwrap_or("jamais");
                    theme::card()
                        .w_full()
                        .p_3()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                // min_w_0 + flex_1 : la colonne doit pouvoir
                                // rétrécir pour que la liste des portées passe
                                // à la ligne au lieu de déborder horizontalement.
                                .min_w_0()
                                .flex_1()
                                .child(div().text_sm().child(agent.nom.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::MUTED))
                                        .child(format!("Portées : {portees}")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::FAINT))
                                        .child(format!(
                                            "Accordé le {} — dernière utilisation : {utilisation}",
                                            agent.accorde_le
                                        )),
                                ),
                        )
                        .child(
                            theme::button(format!("agent-revoquer-{nom}"), "Révoquer", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.agent_reevoquer(nom.clone(), cx)
                                })),
                        )
                }))
        };

        // Hauteur automatique : un size_full figerait la vue à la taille de la
        // fenêtre et annulerait la plage de défilement du conteneur
        // overflow_scroll (views.rs), coupant la liste des agents.
        div()
            .w_full()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(theme::view_header(
                "Agents",
                "Droits d'écriture permanents, révocables à tout moment. \
                 Chaque écriture reste verrouillée, sauvegardée et journalisée (research_log).",
                [],
            ))
            .child(formulaire)
            .child(theme::section_title(format!(
                "Agents autorisés ({})",
                agents.len()
            )))
            .child(liste)
    }

    /// Accorde les portées cochées à l'agent dont le nom est saisi.
    fn agent_autoriser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.database_path.clone() else {
            return;
        };
        let nom = self.agent_nom.read(cx).value().to_string();
        let mut portees: Vec<&str> = Vec::new();
        if self.agent_portee_mcp {
            portees.extend(droits::PORTEES_MCP);
        }
        if self.agent_portee_scripts {
            portees.push(droits::PORTEE_SCRIPTS);
        }
        if portees.is_empty() {
            self.set_status_error("Choisissez au moins une portée (Outils MCP ou Scripts Python)");
            return;
        }
        match droits::accorder(&base, &nom, &portees) {
            Ok(()) => {
                self.set_status_info(format!(
                    "Agent « {} » autorisé — révocable dans cette liste",
                    nom.trim()
                ));
                self.agent_nom
                    .update(cx, |state, cx| state.set_value("", window, cx));
            }
            Err(erreur) => {
                self.set_status_error(format!("Autorisation impossible : {erreur:#}"));
            }
        }
        cx.notify();
    }

    /// Révoque tous les droits d'un agent (effet immédiat).
    fn agent_reevoquer(&mut self, nom: String, cx: &mut Context<Self>) {
        let Some(base) = self.database_path.clone() else {
            return;
        };
        match droits::revoquer(&base, &nom) {
            Ok(true) => self.set_status_info(format!("Droits de « {nom} » révoqués")),
            Ok(false) => self.set_status_error(format!("Aucun droit trouvé pour « {nom} »")),
            Err(erreur) => {
                self.set_status_error(format!("Révocation impossible : {erreur:#}"));
            }
        }
        cx.notify();
    }
}
