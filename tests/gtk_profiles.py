"""Run with xvfb-run -a python3 tests/gtk_profiles.py [--benchmark]. No CLI or network."""
import json
import os
import statistics
import sys
import tempfile
import time

from gtk_forward import load_desktop


def check(benchmark):
    app = load_desktop("unused")
    rows = [dict(name=f"Profile {i:04d}", user="guest", endpoint=f"{i+1:064x}", relay="") for i in range(500)]
    profiles = json.dumps(rows)

    def cli(*args):
        assert args == ("profile", "list", "--json")
        return profiles

    app.cli = cli
    window = app.Window()
    window.show_all()
    while app.Gtk.events_pending():
        app.Gtk.main_iteration()

    def rename(i):
        nonlocal profiles
        rows[0]["name"] = "Zoo" if i % 2 == 0 else "Profile 0000"
        profiles = json.dumps(rows)
        window.reload(rows[0]["name"])

    def search(query):
        window.search.set_text(query)
        window.filter_cards()

    def measure(label, operation, repeats):
        timings = []
        for i in range(repeats):
            start = time.perf_counter()
            operation(i)
            timings.append((time.perf_counter() - start) * 1000)
        print(f"{label}: {statistics.median(timings):.3f} ms median ({repeats} calls, 500 profiles)")

    try:
        if benchmark:
            # Measure the synchronous handlers, including JSON parsing but excluding CLI and painting.
            measure("Unchanged reload", lambda _: window.reload(), 5)
            measure("Rename one", rename, 6)
            measure("Filter", lambda i: search("profile 0" if i % 2 == 0 else "GUEST@0"), 30)
            return

        cards = window.cards.get_children()
        actions = window.actions_button
        window.reload()
        search(" GUEST@0 ")
        assert window.cards.get_children() == cards and window.actions_button is actions
        rename(0)
        assert window.selected_card().profile["name"] == "Zoo" and not window.search.get_text()
        assert window.cards.get_children()[:-1] == cards[1:]
        rename(1)
        assert window.cards.get_children()[1:] == cards[1:]

        # Reload while a query is active. The changed profile must no longer match.
        search("guest@")
        rows[0].update(user="other", notes="new")
        rows[1]["notes"] = "updated"
        profiles = json.dumps(rows)
        window.reload()
        assert not window.cards.get_child_at_index(0).get_child_visible()
        assert window.selected_card().profile == rows[1]
        selected = []
        window.edit_notes = selected.append
        item, = [item for item in window.actions_button.get_popup().get_children() if item.get_label() == "Заметки…"]
        item.activate()
        assert selected == [rows[1]] and selected[0] is window.profiles[1]
        search("нет совпадений")
        assert window.selected_card() is None and not window.dock.get_visible()
        profiles = json.dumps([dict(rows[0], name="Нет совпадений"), *rows[2:]])
        window.reload()
        assert window.selected_card().profile["name"] == "Нет совпадений" and window.dock.get_visible()
        profiles = "[]"
        window.reload()
        assert not window.cards.get_children() and not window.dock.get_visible()
        print("GTK profile reuse, selection, filtering and updated actions passed")
    finally:
        window.destroy()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="sshi-gtk-profiles-") as root:
        os.environ.update(HOME=root, XDG_STATE_HOME=root + "/state", XDG_CONFIG_HOME=root + "/config")
        check("--benchmark" in sys.argv)
