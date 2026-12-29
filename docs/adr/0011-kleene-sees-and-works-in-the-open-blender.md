# 0011: kleene sees and works in the Blender a person has open

Status: accepted
Date: 2026-12-18

## Context

The artist's tools can run Blender without its window, on a file. What the person has open is out of reach then:
"this one", "the selected faces", "what I am looking at" mean nothing to kleene; a change is made in a copy of the
file on disk while the person's own Blender holds another state of it, and they have to save, wait and load again.
The viewport, the first thing an artist judges by, is never seen: only what a script rendered.

## Decision

- A **bridge add-on** in the person's Blender (`crates/kleene-art/src/blender/bridge.py`), put there and turned
  on by `kleene art install`. It listens on `127.0.0.1`, on the first free port of 18770-18779 (one for each
  Blender open), from Blender's own timer: a request is answered on Blender's main thread, between two redraws,
  where `bpy` may be used. A Blender run without a window does not listen.
- **Each side proves one secret before anything is asked**, as kleene and its browser extension do ([ADR 0009](0009-kleene-and-its-extension-prove-themselves.md)):
  `kleene art install` makes `blender-token` in the person's settings folder and writes it beside the add-on,
  both theirs alone to read. kleene sends a number; the add-on answers with the HMAC of it and of its port, and a
  number of its own; kleene's request carries the HMAC of that. A program that listens on the port without the
  secret is asked nothing, and one that connects without it is answered nothing. The code of the proof is the
  core's (`kleene_core::proof`), one for the browser and for Blender.
- Two tools of the artist's server. **`blender_look`** (it only looks): the file, the mode, the active object and
  the selection (in edit mode, the vertices, edges and faces selected), every object with its size and place, and
  the viewport as the person sees it, as a picture. **`blender_live`** runs Python in that Blender with a 3D
  viewport as its context, and shows the viewport after.
- **What kleene does there is one undo step of the person's.** Nothing is saved unless the code saves.
- With several Blenders open the tool asks which, by the end of the file's path. With none it says what is left
  for the person to do, and that `blender` works on a file without a window.
- **The bridge installs and updates itself.** A tool that finds no bridge answering and none installed installs
  it (as `kleene art install` does) and says the one thing left to the person: Blender started again, the Godot
  project reloaded, Unity's window brought forward. One whose files are another kleene's version is written over
  with this version's by the next such tool, and at any time by `kleene_art::refresh_bridges`, which installs
  nothing. What is written unasked into a Unity project is kept out of git by the repository's own
  `.git/info/exclude`. A Godot plugin is not: `project.godot` turns it on, and Godot takes a plugin that is
  turned on and not there out of `project.godot` again (`EditorNode::set_addon_plugin_enabled`), so the two are
  committed together or not at all. A plugin can be turned on in `project.godot` only, not for one person. A
  Godot 3 project (`config_version` below 5) is refused.
- **The Godot editor the same way** (`kleene art install godot`, `godot_look`, `godot_live`): the bridge is a
  plugin of the project (`addons/kleene_bridge`, GDScript), on a port of 18780-18789, with a secret of its own
  (`godot-token`) that lies in the person's settings folder alone, since a project is shared: a person without
  the secret gets a plugin that listens to nobody. It gives the scene edited as its tree, the nodes selected and
  the 3D or 2D view as it is on the screen; code is the body of a GDScript function given the plugin, and what
  it returns, prints and fails with comes back (the engine's log is read while it runs, Godot 4.5 and later).
  Godot keeps no undo step for such code unless the code makes one, and the tool says so.
- The finding and the proof are one piece of code for every program (`crates/kleene-art/src/bridge.rs`); a
  program is an `Editor` (`product.rs`) and the two tools are made from it.
- **The Unity editor too** (`kleene art install unity`, `unity_look`, `unity_live`): the bridge is a package of
  the project (`Packages/com.kleene.bridge`, C#), on a port of 18790-18799, with a secret of its own
  (`unity-token`); where the secret is kept is written into the project's `Library`, which is one computer's. It
  gives the scene edited, the objects with their components and missing scripts, the selection, and the scene from
  where the scene view looks (its camera drawn anew, so without the editor's handles). Unity runs no code it is
  handed: the code, the body of a static method, is built into an assembly of its own outside the project's
  (`AssemblyBuilder`, which does not make the editor load its scripts anew) with the project's assemblies to
  name, loaded and called on the editor's thread. The person's undo takes back what the code recorded with
  `Undo`, and the tool says so. The port is let go before the editor loads its scripts anew and taken after. A
  package that does not compile puts a project into Unity's safe mode: it is compiled by Unity 6000.7 here, and
  uses nothing newer than Unity 2021.3 has. Tried in Unity 6000.7.1 on macOS, on a project in a folder apart:
  the scene read and drawn, an object made, selected and undone, a method of the project's own called, a failing
  and an uncompilable code said, the bridge answering again after a reload of scripts.

## Consequences

- The gate treats `blender_live` as it treats `blender`: code run on the person's computer, asked for outside
  auto mode.
- Blender's window waits while a request runs: long work (a bake, a batch) stays with the tools that run a
  Blender of their own.
- The same shape serves the other programs an artist has open (a Godot or a Unity editor): an add-on of the
  program's own kind, the same proof, the same two tools.

## Tried

In Blender 5.1.2 on macOS, with its settings in a folder apart: the add-on installed into a Blender that never
had one, and turned on at the next start; the scene, the selection and the viewport read; an object added and
another moved by `blender_live`, then both taken back by undo; a failing script said with its traceback; with no
Blender open, how to install said. In Godot 4.8 on macOS, on a project in a folder apart: the plugin installed and
turned on in `project.godot`; the scene's tree and the 3D view read; a node added, given a mesh and selected by
`godot_live`; a value returned and a line printed brought back; a failing and an unparsable code said with the
engine's own message. By tests: the proof both ways, a program with another secret asked nothing,
the bridge's own failure said as it is (`crates/kleene-art/src/live.rs`).
