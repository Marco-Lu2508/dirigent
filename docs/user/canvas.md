# Canvas

A canvas board is a free-form surface on which items are placed. Each item is meant to point at a chat, a file, a
terminal or hold a short note.

## What the pane does now

- Drag the background to pan the board.
- Use the + and − buttons to zoom. The zoom stays between 10 % and 400 %.
- Use the reset button to return to the default view.

The board pane shows an empty board until the board list is loaded. Creating boards, adding items and moving items are
served by the canvas routes, but the pane does not yet offer controls for them. Mouse-wheel zoom, pinch zoom and
dragging items are not in this release.

## Limits

- A board holds at most 200 items.
- An item label holds at most 200 characters.
- Items outside the visible area are not drawn; they are drawn again as soon as they come into view.

## What is verified

The camera (pan and zoom limits), the zoom around a point and the culling of items outside the view are pure functions
with native tests. The cull is timed in `crates/dirigent-ui/tests/canvas_bench.rs`: 200 items and 1,000 pan steps, with
an expectation of a p95 step under 4 ms. That expectation is a test constant. It was not measured on a reference laptop.

Pan and zoom at 60 frames per second with 200 items, and the look of the board in a real browser, were not checked on
this build host. They are manual gates in `docs/user/manual-gates-p4.md`.
