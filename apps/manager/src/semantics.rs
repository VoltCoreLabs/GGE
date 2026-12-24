//! GPUI's public div builder does not expose every AccessKit boolean property.
//! Delegate real layout/paint/actions to the original element; add the actual
//! native disabled/read-only semantics, without a second accessibility tree.
use gpui::{
    A11ySubtreeBuilder, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Window,
};
pub(crate) struct Semantic<E> {
    element: E,
    disabled: bool,
    read_only: bool,
}
impl<E> Semantic<E> {
    pub(crate) fn new(element: E, disabled: bool, read_only: bool) -> Self {
        Self {
            element,
            disabled,
            read_only,
        }
    }
}
impl<E: Element> Element for Semantic<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.element.source_location()
    }
    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.element.a11y_role()
    }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.element.write_a11y_info(node);
        if self.disabled {
            node.set_disabled();
        }
        if self.read_only {
            node.set_read_only();
        }
    }
    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector, bounds, state, window, cx)
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector, bounds, state, prepaint, window, cx);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, prelude::*};
    #[test]
    fn disabled_and_readonly_reach_the_native_accesskit_node() {
        let control = Semantic::new(
            div()
                .id("disabled")
                .role(accesskit::Role::Button)
                .aria_label("Disabled action"),
            true,
            false,
        );
        let mut node = accesskit::Node::new(control.a11y_role().unwrap());
        control.write_a11y_info(&mut node);
        assert!(
            node.is_disabled()
                && !node.is_read_only()
                && !node.supports_action(accesskit::Action::Click)
        );
        let editor = Semantic::new(
            div()
                .id("read-only")
                .role(accesskit::Role::MultilineTextInput)
                .aria_value("exact text"),
            false,
            true,
        );
        let mut node = accesskit::Node::new(editor.a11y_role().unwrap());
        editor.write_a11y_info(&mut node);
        assert!(
            node.is_read_only()
                && !node.is_disabled()
                && !node.supports_action(accesskit::Action::SetValue)
        );
    }
}
