# AGENTS.md

An opinioated, desktop controller for UUNA TEK / iDraw pen plotters (DrawCore boards running GRBL 1.1).
In Rust, using Cargo. 

## Design Philosophy

- There is one and preferably only one way to do it.
- The program is pragmatic. It offers high level options, but not tweaks or arguments for every bit and bob.
- CLI and GUI and code use domain language. Technical details must not leak through to the user or interface.
- Offer one term for one concept. Use that consistently.
- Domain language is documented in ./docs/glossary.md. Extend that, use that.

## Coding Guidelines

- CI performs all checks below. See .github/workflows/ci.yml for details and update when we have additional or changed checks.
- Follow `rust fmt` closely, without exceptions or customizations. Never commit code that does not adhere to format.
- Lint with `cargo check` and `cargo clippy`. Never commit code with warnings or errors.
- Write self-documenting code. Clear, distinctive variables, modules, structs etc.
- Don't comment with inline comment what code does, only comment why we chose this way, and only when that choice is non-standard.
- Unit tests live in the files of the units they test.
- Integration and End to end tests in a tests dir in the crate they test.
- Be pragmatic. Don't write code we don't yet need. Don't try to predict the future.

## Refactoring guidelines

- Refactor on touch. But commit in a separate commit. When we e.g. add a method to an impl, and we see that the existing impl isn't properly
  documented, or not up to standards, we first change the existing code, make a separate commit, then add our changes. These commits
  may be part of the PR.
- Boyscout rule: always leave the code better than you found it.
- If you need larger refactoring, make a separate branch, and merge it into main when it is done. Do this before dealing with the actual change, feature
  or fix.
- Rule of three: If you see the same code three times, refactor it by extracting into a module, function or other abstraction.
- DRY, but semantic. Sometimes pieces of code do the exact same, but live in a different domain, module, etc. Just because their code is the
  same, does not mean they are the same. Keep intention in mind, when DRY-ing.
- Deep modules, small interfaces. Only expose the bare minimum. Never expose attributes, methods, traits, etc, untill they are needed somewhere.
- Don't be afraid to drop or change existing APIs. No need to deprecate them. Keep it clean, never "keep around for some unknown future".

## Documentation guidelines

- All public APIs are documented with rustdoc
- Use markdown files in ./docs. Link to them from README, AGENTS.md or both.
- README must (eventually) only include high level, descriptions and introductions for users and contributors that don't know the project.
- Move chapters from README to ./docs when touching the parts in the README. See refactor on touch. 
- Write in Simple Technical English. Use present tense.
- Write for one or both of the following persona:
  - Aaron, an artist with technical basis. Knows his way around computers. Is familiar with plotting and has experience in the domain. He wants to use plotte.rs
    in his daily workflows.
  - Dave, a developer who knows (some) rust. Is familiar with plotting and plotters, but not experienced. He knows about code, less about the domain of plotting.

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
