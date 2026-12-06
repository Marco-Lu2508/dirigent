-- 0010_canvas: canvas boards and their positioned items (P4, PB12). An item id is chosen by the caller and is unique
-- within its board. Deleting a board removes its items. The store caps a board at 200 items (D13) in code, not here.

CREATE TABLE canvas_boards (
    id   TEXT PRIMARY KEY,
    name TEXT NOT NULL
);

CREATE TABLE canvas_items (
    board_id TEXT    NOT NULL REFERENCES canvas_boards(id) ON DELETE CASCADE,
    id       INTEGER NOT NULL,
    kind     TEXT    NOT NULL,
    x        REAL    NOT NULL,
    y        REAL    NOT NULL,
    w        REAL    NOT NULL,
    h        REAL    NOT NULL,
    z        INTEGER NOT NULL,
    ref_id   TEXT    NOT NULL,
    PRIMARY KEY (board_id, id)
);

CREATE INDEX canvas_items_order ON canvas_items (board_id, z, id);
