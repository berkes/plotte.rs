# AGENTS.md

## UI guidelines

### Grid items

All grid-based lists across all panes follow a single, consistent UI language.

#### Width and separation

- Grid items are limited in width. They fill the whole width of the pane, but no wider.
- Grid items are visually separated, with space between them.

#### Row structure

- Each grid item has a **status icon** on the left.
- Then the **name or textual identifier** in bold, aligned left.
- **Action items** aligned at the right.
- Space between identifier and actions is **elastic**, so actions always align right regardless of identifier length.
- Textual identifiers are **shortened with an ellipsis** (…) when they exceed available width. Hover displays the full item.

#### Multi-line items

- Grid items can span **one or two lines**.
- **First line:** `{icon} {identifier} ___ {actions}`
- **Lines below:** indicate amounts of warnings, progress, etc.
- Additional info (errors, warnings, pen-assignment) lives behind a **collapse/open icon at the right**.
- Clicking the second row opens these details, if they exist.
- More info will be added when needed (e.g. "paper size" of an SVG).

#### Interaction

- Clicking the **title/identifier** changes the preview to the thing it represents, where relevant.
- Actions are dependent on the pane and item, but commonly include **refresh** and **delete**.
- Actions that include a form (like "assign pen") are still only an **icon**; clicking opens a select list, modal, or other form element.

#### Future considerations

- Grid items will become **draggable for reordering** in the future. Implementations must keep interactivity in mind so items can become draggable later.
