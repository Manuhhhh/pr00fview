---
name: Pr00fview
description: A monochrome desktop workspace for reviewing code that agents write, next to what checks it.
colors:
  page: "#090909"
  lean: "#0d0d0d"
  panel: "#101010"
  switch: "#171717"
  function-hover: "#191919"
  selected: "#222222"
  line: "#2a2a2a"
  active-view: "#363636"
  disabled: "#606060"
  muted: "#999999"
  text: "#d4d4d4"
  white: "#f6f6f6"
typography:
  source:
    fontFamily: "JetBrains Mono, JetBrainsMono Nerd Font, Adwaita Mono, Menlo, Consolas, Liberation Mono, DejaVu Sans Mono"
    fontSize: "13px"
    lineHeight: "23px"
  statement:
    fontFamily: "JetBrains Mono, JetBrainsMono Nerd Font, Adwaita Mono, Menlo, Consolas, Liberation Mono, DejaVu Sans Mono"
    fontSize: "13px"
    lineHeight: "22px"
  label:
    fontFamily: "system-ui"
    fontSize: "12px"
    lineHeight: "20px"
rounded:
  control: "4px"
  switch: "6px"
spacing:
  detail: "8px"
  block: "16px"
  margin: "20px"
components:
  view-switch:
    backgroundColor: "{colors.switch}"
    rounded: "{rounded.switch}"
    padding: "3px"
  view-active:
    backgroundColor: "{colors.active-view}"
    textColor: "{colors.white}"
    rounded: "{rounded.control}"
    height: "26px"
    padding: "0px 13px"
  step:
    size: "28px"
    rounded: "{rounded.control}"
    textColor: "{colors.white}"
  file-heading:
    backgroundColor: "{colors.panel}"
    height: "44px"
    padding: "0px 20px"
  source-selected:
    backgroundColor: "{colors.selected}"
    textColor: "{colors.white}"
    typography: "{typography.source}"
  function:
    backgroundColor: "{colors.panel}"
    padding: "11px 20px"
  function-selected:
    backgroundColor: "{colors.selected}"
---

# Pr00fview design system

## Overview

**Facing pages**

Rust and Lean share one selection. A reviewer can follow a function across the two panes by matching the highlighted rows.

- Keep both texts at the same size.
- Reserve the margins for line references and link status.

## Colors

Use soft gray for code, brighter white for names and selection, and muted gray for metadata. Keep the status markers distinguishable by shape.

## Typography

Set source, statements and identifiers in the first available monospace family. Use semibold for filenames, function names and theorem names. Use the system face for controls and status text.

## Layout

Align file headings and theorem blocks to the same margin. Give Rust 52% of the split. Below 880px, stack equal panes with Rust above Lean. Below 720px, omit the footer counts by status. Below 540px, retain the logo alone beside the module.

## Elevation & Depth

Separate flat panes with single-pixel rules. Use no shadows or animation.

## Shapes

Keep rows square. Round only the view switch, its segments and the navigation buttons.

## Components

The selected Rust line has a bright 2px left edge. Clicking either function row reveals its counterpart while keeping the clicked pane still. Arrow keys and footer buttons reveal both sides.

Use a filled dot for a name match, a ring for a missing contract and an exclamation mark for `sorry`. Repeat the marker with a text label in the Lean pane.

## Do's and Don'ts

- Do keep “Pruebas sin verificar” visible in every view.
- Don't imply that a name match establishes proof or contract sufficiency.
