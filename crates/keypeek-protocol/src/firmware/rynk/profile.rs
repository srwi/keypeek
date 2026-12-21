//! Editor profile for RMK. Empty, because the Rynk driver does not write keymaps.

use crate::key_presenter::StandardKeyPresenter;
use keypeek_core::keymap_editor::draft::EditorSection;
use keypeek_core::keymap_editor::profile::{EditorProfile, SidebarSection};
use keypeek_core::keymap_editor::{CandidateGroup, FeatureManifest, LayerTapTarget};
use keypeek_core::{KeyPresenter, KeySpec, LayoutKey};

#[derive(Debug, Default, Clone, Copy)]
pub struct RynkEditorProfile;

impl KeyPresenter for RynkEditorProfile {
    fn present_key(&self, spec: &KeySpec, layer_names: &[String]) -> Option<LayoutKey> {
        StandardKeyPresenter.present_key(spec, layer_names)
    }
}

impl EditorProfile for RynkEditorProfile {
    fn presenter(&self) -> &dyn KeyPresenter {
        &StandardKeyPresenter
    }

    fn name(&self) -> &'static str {
        "RMK"
    }

    fn sidebar_sections(&self) -> &[SidebarSection<FeatureManifest>] {
        &[]
    }

    fn tap_categories(&self) -> &'static [CandidateGroup] {
        &[]
    }

    fn section_groups(&self, _section: EditorSection) -> &'static [CandidateGroup] {
        &[]
    }

    fn layer_groups(
        &self,
        _layer_count: usize,
        _layer_names: &[String],
        _tap: LayerTapTarget,
    ) -> Vec<CandidateGroup> {
        Vec::new()
    }
}
