- Always use the freya skill to write better code
- Use `new_a` instead of `make_a`.
- Remove unnecessary `.into_element()` calls. Pass builders and components directly to APIs accepting `IntoElement`, and return concrete builders or `impl IntoElement` when no type erasure is needed. Keep conversions where heterogeneous branches or an API requiring `Element` need a common type.
- Replace `.cross_align(Alignment::Center).main_align(Alignment::Center)` with `.center()` when the builder supports it.
- Types passed through context must expose a `Type::get()` method that consumes the context internally. Cache render-time lookups with `use_hook(Type::get)`. Keep getters hook-free using `consume_context` or `try_consume_context` so event handlers and existing hook initializers can call them directly without nesting hooks. Preserve optional lookups with `try_get()` or an optional `get()` result, and preserve existing defaults when context is absent.
- Always leave an empty line between method implementations.
- Always leave an empty line between distinct sections of code logic.
- Tests should belong in the tests folder, not in src, and never use #[path] to reference them.
- Avoid free functions when the behavior belongs to a related struct or enum. Implement it there as an instance method or an associated function when no instance is needed, e.g. `Session::validate_size` instead of a free `validate_size` function. Error constructors and error-mapping helpers belong on the error type, e.g. `ApiError::bad_request` and `ApiError::internal` instead of free `bad_request` and `internal` functions.
- Avoid unnecssary clonning, and redefinition of Copy variables
- Import local APIs with `use` and refer to them by their imported names everywhere else. Do not inline `crate::Type`, `crate::CONSTANT`, `crate::module::function`, or other fully qualified local API paths in expressions, signatures, type annotations, generics, or patterns. This applies to crate-root items too, across application code, tests, and examples. For example, write `use crate::workspace::WorkspaceStation` and then `WorkspaceStation`, or `use crate::{KeyboardInset, MobileLayout}` and then `KeyboardInset` and `MobileLayout`. Keep `crate::` in import declarations. Use conditional imports for `#[cfg]`-gated APIs where practical, and keep inline qualified paths only when genuinely necessary to resolve ambiguity.
- Split logic into focused files or modules when a file brings together several substantial responsibilities or major crate integrations. Group related behavior together and keep orchestration separate from implementation details. Don't split files solely because of their line count or create tiny modules without a clear responsibility.
- Split distinct app views into separate files rather than putting multiple screens, dialogs, and their supporting components in one views file. Keep each view's closely related helpers together, and keep the app shell focused on composing views.
- Prefer native async APIs and `.await` over wrapping synchronous APIs in `blocking::unblock` or `spawn_blocking` whenever practical. Use blocking adapters only for genuinely blocking operations without a suitable async API, and never run blocking work directly on async/UI threads.

## UI layout

- Android keeps route declarations in `crates/marcterm-android/src/shell/routes.rs` and groups screens and their private controls in `shell/pages/`.
- Desktop groups device and session views in `crates/marcterm-desktop/src/shell/devices/` and workspace views in `shell/workspace/`. Shared desktop menu and titlebar controls live in `shell/chrome/`.
- Shared features live in `crates/marcterm-ui/src/remote/`, `src/settings/`, and `src/workspace/`. Keep generic reusable controls in `src/ui/` and feature-specific controls with their feature.

## Test quality

Tests should protect Marcterm behavior, application policy, or a real integration boundary. Prefer focused tests over large fixtures, but do not add tests just to exercise code or increase the count.

### Tests not to include

- Do not test third-party framework behavior in isolation. Generic Freya button sizing, ripple coverage, and scroll momentum belong in Freya. Here, test the actual Marcterm component or interaction that depends on them.
- Do not keep synthetic copies of application layouts when an existing test exercises the real component and catches the same regression. Temporary diagnostic fixtures should not become permanent tests by default.
- Do not add constructor, getter, or setter tests that only assert the values just supplied. Keep tests for meaningful validation, application defaults, invariants, or side effects.
- Do not rely on serialization round trips alone to prove wire compatibility. Assert the expected message shape or bytes so matching encoder and decoder mistakes cannot pass unnoticed.
- Do not add assertions that cannot fail meaningfully, such as checking that a profile excludes a password when the scenario never supplied one.
- Do not claim UI behavior based only on counts of arbitrary elements with matching dimensions. Identify the actual rows, actions, or accessibility labels and assert the intended behavior.
- Do not duplicate the same scenario and assertions without an additional failure mode or integration boundary. Unit and integration coverage of the same requirement can both be useful when they catch different failures.
- Do not keep production helpers or alternate APIs alive solely so old tests can call them. Retarget coverage to the implementation the application actually uses.

### Placement and maintenance

- Put tests in the crate that owns the behavior. Wire encoding and shared message caching belong in `marcterm-protocol`, not session tests that never create a session.
- Follow the current action and transport paths. UI tests should exercise dispatched actions where appropriate, and transport fixtures must support the required control handshake and terminal attachment lifecycle.
- After a refactor, verify that each test still reaches its intended assertion and does not fail earlier because its fixture describes an obsolete architecture.
- Rewrite stale tests when their requirements remain valid. Do not delete security, ownership, cancellation, backpressure, persistence, or replay guarantees just because their old fixtures no longer work.
- Small tests are not automatically low value. Judge what regression they detect, not their length or whether they instantiate a type.
- Default to cheap compilation checks instead of repeatedly running tests. When test execution is requested, prefer the affected test or package over the whole suite.

## Code simplifications

Apply these when touching the relevant code. The examples identify existing cleanup opportunities, not a requirement to rewrite unrelated code. Preserve behavior, task lifetimes, protocol compatibility, and security checks.

### Prefer existing APIs

- Don't use `radio.write_channel(channel)` when `channel` is already the radio's channel. Use `radio.write()`. This applies throughout the UI crates. Keep explicit channels for `AppStation` writes and writes targeting a different channel.
- Don't repeat the current channel in `radio.slice_mut(channel, selector)` or `radio.slice(channel, selector)`. Use `slice_mut_current(selector)` or `slice_current(selector)`. See `WorktreeFilterRow` in `crates/marcterm-desktop/src/shell/workspace/tab_bar/worktrees.rs`.
- Don't wrap an `EventHandler` in a closure that only calls it. Pass the handler directly when the builder accepts it, as with controls in the desktop titlebar. Keep closures that transform arguments or cancel events.
- Don't clone `Copy` handles such as `State`, radio handles, or IDs. Capture them directly. Check the actual dependency implementation before removing clones: the current Freya `EventHandler` is `Clone`, not `Copy`, and shared closures can require its clones.
- Don't spell out a horizontal or vertical direction when that builder provides `.horizontal()` or `.vertical()`. Don't repeat both center alignments when `.center()` expresses the same layout. Check each builder's API rather than assuming all builders have these methods.
- Don't use `.width(Size::fill()).height(Size::fill())` when `.expanded()` expresses the same sizing. Use `.expanded()` instead.
- Don't construct a `label()` just to display unstyled text. Use `.child("Text")` or `.child(text)` when no label-specific styling or behavior is needed.
- Don't repeat consecutive `.maybe_child(show.then(...))` calls for the same condition. Use one `.maybe(show, |el| ...)` around the conditional children. Keep hooks in these views unconditional.
- Don't duplicate an element constructor across an `Option` match just to set one property. Use the builder's `.map(option, |el, value| ...)`. Check that the builder supports `.map` before using it.
- Don't use reactive `.read()` in event handlers or background tasks when no subscription is intended. Use `.peek()`. Keep `.read()` in rendering and effects that must track changes.
- Don't write the same reactive value repeatedly when notifications are unnecessary. Use `set_if_modified`, as already done for measured sizes, keyboard insets, and drag hover. This applies to reactive hover state, not to `Cell::set`.
- Don't rescan `state.tabs` by ID when `state.tab(id)` or `state.tab_mut(id)` already expresses the lookup. See the shell-exit overlay in `crates/marcterm-ui/src/workspace/terminal/surface.rs` and `create_tab_group` in `crates/marcterm-ui/src/workspace/state/mod.rs`.
- Don't wrap an already-async operation in `spawn_blocking` plus `futures::executor::block_on` when it already offloads its blocking work. Await `marcterm_projects::list_worktrees` directly in `crates/marcterm-server/src/api/projects.rs`. Keep blocking filesystem, PTY, keyring, and blocking HTTP work off async/UI threads.

### Consolidate repeated behavior

- Don't duplicate the rename lifecycle in `GroupRow` and `TabButton`. Share a focused rename component or hook for editing, focus tracking, cancellation, and commit. Keep the actual tab/group mutation in the model. See `crates/marcterm-desktop/src/shell/chrome/rename.rs`.
- Don't repeat `match GroupTarget` at every group action. Put the dispatch for rename, dissolve, and toggle on `GroupTarget`, while keeping worktree and tab group semantics distinct. See `crates/marcterm-desktop/src/shell/workspace/tab_bar/groups.rs`.
- Don't repeat the same themed hover colors and input overrides in each component. Use the existing `AppTheme` preferences in `crates/marcterm-ui/src/theme.rs`, adding a named component theme only when there is a genuine reusable variant. Preserve intentional one-off terminal styling.
- Don't clone a whole panel tree just to mutate one leaf or swap two leaves. Prefer targeted mutable tree operations in `PanelNode` for `split`, `close_panel`, and `swap_panels`. Preserve watcher ownership and avoid placeholder nodes that can cancel live tasks. See `crates/marcterm-ui/src/workspace/state/panels.rs`.
- Don't collect all leaf IDs and then search the tree again for every handle when the operation needs the leaves themselves. Add a leaf visitor or iterator on `PanelNode`. Keep ID collection where positional indexing is actually needed, such as saved active-leaf selection. See terminal cleanup and session attachment in `crates/marcterm-ui/src/workspace/state/mod.rs`.
- Don't clone full `Worktree` values just to sort names or inspect order. Sort borrowed worktrees or indices, and clone only when constructing owned UI props.
- Don't repeat local-versus-server worktree fetching in refresh and restore. Put the backend selection in a workspace operation, as already done for project detection. Preserve the different error policies at the call sites. See `crates/marcterm-ui/src/workspace/projects/loading.rs` and `crates/marcterm-ui/src/workspace/mod.rs`.
- Don't repeat remote JSON loading and saving in `RecentProject::touch_many_on` and `ProjectPrefs::load_on`. Give `StateDir` an explicit-backend load/save path and delegate contextual wrappers to it. Preserve explicit backend selection in background work rather than relying on whichever UI context is current. See `crates/marcterm-ui/src/workspace/persistence.rs`.
- Don't rebuild authenticated HTTP request boilerplate for each client endpoint. Extend the existing `Connection` request helpers and use typed deserialization for stable responses instead of `Value` followed by repeated `from_value`. Preserve response-size limits, empty responses, redirect policy, and special conflict handling. See `crates/marcterm-client/src/lib.rs`.
- Don't branch on human-readable error text such as `"Session not found"`, `"Login expired or revoked"`, or a `"Too many"` prefix. Use a small typed error or status classification, and format the user-facing message at the boundary. See `crates/marcterm-ui/src/workspace/stream.rs`, `crates/marcterm-ui/src/remote/mod.rs`, and `crates/marcterm-server/src/api/auth.rs`.
- Don't rebuild stream command JSON by hand when a tagged serializable enum can express the same wire format. Serialize `StreamCommand` with the existing protocol's tag and field names. Keep compatibility with the server's `ClientMessage`. See `crates/marcterm-client/src/transport.rs`.
- Don't duplicate temporary-file write, sync, and persist sequences inside the server. Extend or reuse `AtomicFile` for workspace documents without changing atomic replacement, file permissions, or validation. See `crates/marcterm-server/src/storage.rs` and `crates/marcterm-server/src/workspace.rs`. Don't add a new cross-workspace abstraction just to share a few lines.
- Don't duplicate Java VM attachment and activity wrapping in each Android bridge call. Put a scoped activity-call helper on the Android adapter and keep JNI references inside that scope. See `keyboard_height`, `show_keyboard`, and `AndroidClient::clipboard` in `crates/marcterm-android/src/lib.rs`.

### Avoid false simplifications

- Don't remove `blocking::unblock`, bounded queues, output batching, shared event encoding, replay sequence checks, controller generations, or stale-result generations merely to shorten the code. They provide responsiveness, backpressure, protocol correctness, and race protection.
- Don't replace `spawn_in_window` with component-scoped `spawn` indiscriminately. Workspace tasks may need to survive component remounts. Keep explicit cancellation and the `PanelTask` cleanup ownership.
- Don't turn every stateless helper into a component or invent a struct solely to hold unrelated functions. Prefer instance methods or associated functions on related existing structs or enums. Use components for reusable hook-owning UI.
