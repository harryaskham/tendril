#!/usr/bin/env python3
"""A small real window for scripts/live/check.py to work: a form with named controls.

SIGUSR1 puts a Discard button where Save was. SIGUSR2 adds a second Save. SIGHUP opens another window
over this one, with a Trail field of its own.
"""

import signal

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

FIELDS = ("Trail", "Distance", "Notes")


def button(label: str, clicked) -> Gtk.Button:
    made = Gtk.Button(label=label)
    made.connect("clicked", clicked)
    made.show()
    return made


def main() -> None:
    window = Gtk.Window(title="Trail log")
    window.set_default_size(560, 420)
    window.connect("destroy", Gtk.main_quit)
    grid = Gtk.Grid(row_spacing=28, column_spacing=16, margin=28)
    window.add(grid)

    fields = {}
    for row, name in enumerate(FIELDS):
        # The fields have no names of their own, only labels, as in most programs.
        label = Gtk.Label(label=name, xalign=0)
        field = Gtk.Entry(hexpand=True)
        label.set_mnemonic_widget(field)
        grid.attach(label, 0, row, 1, 1)
        grid.attach(field, 1, row, 1, 1)
        fields[name] = field

    status = Gtk.Label(label="Not saved", xalign=0)
    left = Gtk.Box(spacing=8)

    def save(_button: Gtk.Button) -> None:
        # Answer late, as a program that talks to a server does.
        GLib.timeout_add(350, lambda: status.set_text(f"Saved {fields['Trail'].get_text()}"))

    def discard(pressed: Gtk.Button) -> None:
        pressed.destroy()
        GLib.timeout_add(500, lambda: left.pack_end(button("Restore", restore), False, False, 0))

    def restore(pressed: Gtk.Button) -> None:
        pressed.destroy()
        status.set_text("Restored")

    def add_discard() -> bool:
        made = button("Discard", discard)
        left.pack_start(made, False, False, 0)
        left.reorder_child(made, 0)
        return True

    def add_save() -> bool:
        grid.attach(button("Save", save), 1, len(FIELDS) + 2, 1, 1)
        return True

    def open_old_log() -> bool:
        old = Gtk.Window(title="Old log")
        old.set_default_size(560, 420)
        label = Gtk.Label(label="Trail", margin=28)
        field = Gtk.Entry(hexpand=True, valign=Gtk.Align.START, margin=28)
        label.set_mnemonic_widget(field)
        row = Gtk.Box()
        row.add(label)
        row.add(field)
        old.add(row)
        old.show_all()
        old.move(*window.get_position())
        old.present()
        return True

    left.add(button("Save", save))
    grid.attach(left, 0, len(FIELDS), 1, 1)
    grid.attach(button("Close", lambda _: window.close()), 1, len(FIELDS), 1, 1)
    grid.attach(status, 0, len(FIELDS) + 1, 2, 1)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, add_discard)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR2, add_save)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGHUP, open_old_log)

    window.show_all()
    Gtk.main()


if __name__ == "__main__":
    main()
