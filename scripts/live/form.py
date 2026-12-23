#!/usr/bin/env python3
"""A small real window for scripts/live/check.py to work: a form with named controls."""

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

FIELDS = ("Trail", "Distance", "Notes")


def main() -> None:
    window = Gtk.Window(title="Trail log")
    window.set_default_size(560, 420)
    window.connect("destroy", Gtk.main_quit)
    grid = Gtk.Grid(row_spacing=28, column_spacing=16, margin=28)
    window.add(grid)

    fields = {}
    for row, name in enumerate(FIELDS):
        label = Gtk.Label(label=name, xalign=0)
        field = Gtk.Entry(hexpand=True)
        label.set_mnemonic_widget(field)
        field.get_accessible().set_name(name)
        grid.attach(label, 0, row, 1, 1)
        grid.attach(field, 1, row, 1, 1)
        fields[name] = field

    status = Gtk.Label(label="Not saved", xalign=0)

    def save(_button: Gtk.Button) -> None:
        # Answer late, as a program that talks to a server does.
        GLib.timeout_add(350, lambda: status.set_text(f"Saved {fields['Trail'].get_text()}"))

    save_button = Gtk.Button(label="Save")
    save_button.connect("clicked", save)
    close_button = Gtk.Button(label="Close")
    close_button.connect("clicked", lambda _button: window.close())
    grid.attach(save_button, 0, len(FIELDS), 1, 1)
    grid.attach(close_button, 1, len(FIELDS), 1, 1)
    grid.attach(status, 0, len(FIELDS) + 1, 2, 1)

    window.show_all()
    Gtk.main()


if __name__ == "__main__":
    main()
