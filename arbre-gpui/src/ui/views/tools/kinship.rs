use gpui::{AnyElement, Context, Div, Stateful, div, prelude::*, px, rgb};

use crate::model::{PersonId, Relative};
use crate::ui::GenealogyApp;
use crate::ui::theme;
use crate::view_model::{PathDirection, kinship, shortest_path, siblings};

impl GenealogyApp {
    pub(in crate::ui) fn kinship_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let target = if self.kinship_target_pinned {
            self.kinship_target.unwrap_or(root)
        } else {
            root
        };
        let target_label = if self.kinship_target_pinned {
            "Depuis la personne choisie, vers"
        } else {
            "Mémorisez une personne pour la comparer à une autre"
        };
        let target_name = self
            .tree
            .person(target)
            .map(|person| person.full_name.clone())
            .unwrap_or_else(|| format!("n° {target}"));
        let inference = kinship(&self.tree, root, target);
        let path = shortest_path(&self.tree, root, target);
        let mut path_views: Vec<AnyElement> = Vec::new();
        if let Some(card) = self.compact_person_card(root, None, "kinship-start", true, cx) {
            path_views.push(card.into_any_element());
        }
        if let Some(steps) = &path {
            for step in steps {
                let direction = match step.direction {
                    PathDirection::Parent => "parent",
                    PathDirection::Child => "enfant",
                    PathDirection::Spouse => "conjoint",
                };
                let proof = self.relation_proof_text(Relative {
                    relation_id: step.relation_id,
                    person_id: step.to,
                });
                path_views.push(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .py_2()
                        .child(
                            div()
                                .text_color(rgb(theme::ACCENT))
                                .child(format!("↓ {direction}")),
                        )
                        .child(
                            div()
                                .max_w(px(420.))
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(proof),
                        )
                        .into_any_element(),
                );
                if let Some(card) = self.compact_person_card(
                    step.to,
                    None,
                    &format!("kinship-{}", step.relation_id),
                    step.to == target,
                    cx,
                ) {
                    path_views.push(card.into_any_element());
                }
            }
        }
        let sibling_ids = siblings(&self.tree, root);
        let sibling_cards = sibling_ids
            .iter()
            .filter_map(|id| self.compact_person_card(*id, None, "sibling", false, cx))
            .collect::<Vec<Stateful<Div>>>();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(theme::view_header(
                "Parenté",
                format!("{target_label} · {target_name}"),
                [],
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        theme::button(
                            "set-kinship-target",
                            "Mémoriser cette personne",
                            self.kinship_target_pinned,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.kinship_target = Some(root);
                            this.kinship_target_pinned = true;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button(
                            "follow-kinship-target",
                            "Suivre la personne actuelle",
                            !self.kinship_target_pinned,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.kinship_target = Some(root);
                            this.kinship_target_pinned = false;
                            cx.notify();
                        })),
                    ),
            )
            .child(theme::hint(
                "Mémorisez une personne, puis recherchez l’autre : le chemin le plus court entre les deux s’affiche.",
            ))
            .child(
                theme::card()
                    .child(theme::overline("LIEN DE PARENTÉ · DÉDUCTION (C)"))
                    .child(theme::title(inference.label.to_string())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(path_views)
                    .when(path.is_none(), |this| {
                        this.child("Aucun chemin de relation trouvé")
                    }),
            )
            .when(!sibling_ids.is_empty(), |this| this.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT))
                            .child("Frères et sœurs"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child("Déduits d’au moins un parent commun (C), et non d’une relation SQLite directe."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(sibling_cards),
                    ),))
    }
}
