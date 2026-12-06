use super::*;
use crate::model::navigation::{
    NavigationCommand, NavigationDirection, SearchMatch, SearchState, find_matches_with_visibility,
    navigate_target_with_visibility, replace_matches, validate_doc_pos,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct NavigationState {
    pub search: SearchState,
    by_block: HashMap<BlockId, Vec<usize>>,
}

impl NavigationState {
    fn index_matches(&mut self) {
        self.by_block.clear();
        for (index, fragment) in self.search.matches.iter().enumerate() {
            self.by_block
                .entry(fragment.block_id)
                .or_default()
                .push(index);
        }
    }

    pub(crate) fn matches_in_block(
        &self,
        block_id: BlockId,
    ) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
        self.by_block
            .get(&block_id)
            .into_iter()
            .flatten()
            .filter_map(|&index| {
                let search_match = self.search.matches.get(index)?;
                Some((
                    search_match.range.clone(),
                    self.search.active == Some(index),
                ))
            })
    }
}

impl RichDocumentView {
    pub(super) fn search_state(&self) -> &SearchState {
        &self.navigation.search
    }

    pub(super) fn execute_navigation_command_inner(
        &mut self,
        command: &NavigationCommand,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        match command {
            NavigationCommand::GoTo(target) => {
                let current = self.selection.as_ref().and_then(|sel| match sel {
                    DocumentSelection::Text { focus, .. } => Some(focus),
                    DocumentSelection::TableCells { .. } => None,
                });
                let Some(pos) =
                    navigate_target_with_visibility(&self.document, target, current, |block, _| {
                        self.flow.heading_collapsed(block)
                    })
                else {
                    return CommandOutcome::NoOp;
                };
                self.select_navigation_position(pos, cx)
            }
            NavigationCommand::Find { query, options } => {
                self.navigation.search = SearchState {
                    query: query.clone(),
                    options: *options,
                    matches: self.find_view_matches(query, *options),
                    active: None,
                };
                self.navigation.index_matches();
                let Some(found) = self
                    .navigation
                    .search
                    .advance(NavigationDirection::Next)
                    .cloned()
                else {
                    cx.notify();
                    return CommandOutcome::NoOp;
                };
                self.select_search_match(&found, cx)
            }
            NavigationCommand::FindNext | NavigationCommand::FindPrevious => {
                let direction = if matches!(command, NavigationCommand::FindNext) {
                    NavigationDirection::Next
                } else {
                    NavigationDirection::Previous
                };
                let Some(found) = self.navigation.search.advance(direction).cloned() else {
                    return CommandOutcome::NoOp;
                };
                self.select_search_match(&found, cx)
            }
            NavigationCommand::Replace { replacement } => {
                let Some(active) = self.navigation.search.active else {
                    return CommandOutcome::NoOp;
                };
                let Some(found) = self.navigation.search.matches.get(active).cloned() else {
                    return CommandOutcome::NoOp;
                };
                let caret = self
                    .document
                    .doc_pos_for_block(found.block_id, found.range.start + replacement.len());
                let tx = replace_matches(&self.document, &[found], replacement);
                self.apply_search_replacement(tx, caret, cx)
            }
            NavigationCommand::ReplaceAll { replacement } => {
                let tx =
                    replace_matches(&self.document, &self.navigation.search.matches, replacement);
                let caret = tx.steps.iter().rev().find_map(|step| {
                    let Step::DeleteRange { block_id, range } = step else {
                        return None;
                    };
                    let position = self.document.doc_pos_for_block(*block_id, range.start)?;
                    self.position_is_visible(&position).then_some(position)
                });
                self.apply_search_replacement(tx, caret, cx)
            }
        }
    }

    fn apply_search_replacement(
        &mut self,
        transaction: Transaction,
        caret: Option<DocPos>,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        if transaction.steps.is_empty() {
            return CommandOutcome::NoOp;
        }
        let selection_after = caret
            .clone()
            .map(|pos| DocumentSelection::caret(pos, Affinity::Downstream));
        let transaction = transaction.with_selections(self.selection.clone(), selection_after);
        self.apply_transaction(transaction, true, cx);
        self.pending_reveal = caret;
        CommandOutcome::Executed
    }

    pub(super) fn jump_to_position(
        &mut self,
        pos: &DocPos,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let Some(pos) = validate_doc_pos(&self.document, pos) else {
            return CommandOutcome::NoOp;
        };
        if !self.position_is_visible(&pos) {
            return CommandOutcome::TargetHidden;
        }
        self.select_navigation_position(pos, cx)
    }

    fn select_navigation_position(
        &mut self,
        pos: DocPos,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        if !self.position_is_visible(&pos) {
            return CommandOutcome::TargetHidden;
        }
        let selection = DocumentSelection::caret(pos.clone(), Affinity::Downstream);
        self.history.break_coalescing();
        self.ime_preedit = None;
        self.update_selection(Some(selection), cx);
        self.reset_caret_blink(cx);
        self.pending_reveal = Some(pos);
        cx.notify();
        CommandOutcome::Executed
    }

    fn select_search_match(
        &mut self,
        found: &SearchMatch,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let Some(start) = self
            .document
            .doc_pos_for_block(found.block_id, found.range.start)
        else {
            return CommandOutcome::NoOp;
        };
        let Some(end) = self
            .document
            .doc_pos_for_block(found.block_id, found.range.end)
        else {
            return CommandOutcome::NoOp;
        };
        if !self.position_is_visible(&start) {
            return CommandOutcome::TargetHidden;
        }
        self.history.break_coalescing();
        self.ime_preedit = None;
        self.update_selection(
            Some(DocumentSelection::Text {
                anchor: start.clone(),
                focus: end,
                affinity: Affinity::Downstream,
                goal_x: None,
                stored_marks: None,
            }),
            cx,
        );
        self.reset_caret_blink(cx);
        self.pending_reveal = Some(start);
        cx.notify();
        CommandOutcome::Executed
    }

    pub(super) fn refresh_search_matches(&mut self) {
        if self.navigation.search.query.is_empty() {
            return;
        }
        self.navigation.search.matches = self.find_view_matches(
            &self.navigation.search.query,
            self.navigation.search.options,
        );
        self.navigation.search.active = None;
        self.navigation.index_matches();
    }

    fn find_view_matches(
        &self,
        query: &str,
        options: crate::model::navigation::SearchOptions,
    ) -> Vec<SearchMatch> {
        find_matches_with_visibility(&self.document, query, options, |block, _| {
            self.flow.heading_collapsed(block)
        })
    }

    fn position_is_visible(&self, pos: &DocPos) -> bool {
        let Some(top_id) = pos.top_level_block_id() else {
            return false;
        };
        self.document.top_level_index(top_id).is_some_and(|index| {
            self.document
                .top_level_visibility_with(|block, _| self.flow.heading_collapsed(block))
                .nth(index)
                .unwrap_or(false)
        })
    }
}
