# UI files (`.ui`)

A `.ui` file is one screen's UI tree (HUD, bag, shop, menu) stored in the game,
usually under `ui/`. An entity with the `Ui` component and `source: "ui/hud.ui"`
draws it ([components.md](components.md), [abi.md](abi.md), "Screens"). E-30.

The format is the same schema as the tree a module returns from `ymer_ui`
([abi.md](abi.md), "UI export"), written in RON instead of JSON: the same node
kinds, fields, defaults and limits, and the same parser (`ymer_runtime::game_ui::parse_ui_file`).
A tree that works from the module works as a file, and the other way round.

```ron
// ui/hud.ui
(
    version: 1,
    nodes: [
        (kind: "row", id: "health", anchor: "top_left", offset: [8, 8], gap: 4, children: [
            (kind: "image", image: "ui/heart.png", size: [16, 16]),
            (kind: "label", id: "hp_label", text: "HP", color: "#d8d0c0"),
        ]),
        (kind: "panel", id: "frame", anchor: "bottom_right", padding: 6,
         nine_slice: (image: "ui/frame.png", size: [48, 48], border: 16),
         children: [
            (kind: "column", gap: 2, children: [
                (kind: "button", id: "bag", text: "Bag"),
            ]),
        ]),
    ],
)
```

## Shape

- The top level is a struct with `nodes` (required, a list) and `version`
  (optional, must be `1`). Nothing else.
- A node is a struct `(kind: "...", ...)`. Values that name a choice are
  strings (`kind: "label"`, `anchor: "center"`), colours are `"#rrggbb"` or
  `"#rrggbbaa"`, pairs are lists (`[8, 8]`). RON comments (`//`, `/* */`) and
  trailing commas are allowed.
- `kind`: `panel`, `row`, `column`, `label`, `button`, `image`, `bar`,
  `spacer`, `text_field`. Every field and its rules are in the table in
  [abi.md](abi.md), "UI export".

The parts a screen is usually made of:

| Want | Write |
|---|---|
| Text | `(kind: "label", text: "...", font_size: 20, color: "#...")` |
| Row or column | `(kind: "row", gap: 4, children: [...])`, `(kind: "column", ...)`, or `(kind: "panel", layout: "stack", ...)` |
| Image from the game | `(kind: "image", image: "ui/icon.png", size: [32, 32])`; the name is the asset path, as for sprites |
| Nine-slice frame | `nine_slice: (image: "ui/frame.png", size: [w, h], border: b)` on any node; `size` and `border` in image pixels, `2 * border` must fit in the image |
| Placement | `anchor` (`top_left` ... `bottom_right`) and `offset: [x, y]` for top nodes and children of a `stack` |
| Button | `(kind: "button", id: "buy", text: "Buy")`; the click reaches the module's `ymer_ui` as `"buy"` |

## Anchors

Top nodes are placed in the full screen by their `anchor`. A top node without
one takes the anchor of the screen's `Ui` component, so a window file can leave
it out and be centred by `Ui(anchor: center)`.

## Second screen

A top node with `screen: 1` is drawn on the device's second screen (the lower one on a Nintendo
3DS) and anchored in it. With one screen the field changes nothing. See "Platforms" in
[abi.md](abi.md).

## Validation

A file is checked when the screen is first drawn; an invalid file is logged in
the console once, naming the file, the node (`nodes[0].children[1] ("x")`) and
the field, and that screen is skipped. The limits are those of the ABI:

- at most 1 MiB, UTF-8;
- at most 2000 nodes and depth 24 (top nodes are depth 1);
- unknown fields and unknown kinds are errors;
- non-empty ids are unique in the file; buttons and text fields need one;
- numbers within +-1e6, `font_size` 1 to 512.

Ids should also be unique across the screens shown at the same time: clicks are
reported by id only.

Image names are not checked against the game's files, as in the module's tree.
