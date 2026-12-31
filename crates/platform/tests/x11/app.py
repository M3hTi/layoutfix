"""A window with one text field, for tests/x11.rs. argv[1]: gtk3 | gtk4 | qt6.
stdin: one JSON string per line = replace the text. stdout: the text as JSON after every change."""
import json, sys

kind = sys.argv[1]
report = lambda text: print(json.dumps(text), flush=True)

if kind == "qt6":
    from PyQt6.QtCore import QSocketNotifier
    from PyQt6.QtWidgets import QApplication, QPlainTextEdit

    app = QApplication([])
    box = QPlainTextEdit()
    box.setWindowTitle("layoutfix-test")
    box.textChanged.connect(lambda: report(box.toPlainText()))
    stdin = QSocketNotifier(0, QSocketNotifier.Type.Read)
    stdin.activated.connect(lambda: box.setPlainText(json.loads(sys.stdin.readline())))
    box.resize(500, 200)
    box.show()
    app.exec()
else:
    import gi

    gi.require_version("Gtk", "3.0" if kind == "gtk3" else "4.0")
    from gi.repository import GLib, Gtk

    view = Gtk.TextView()
    buf = view.get_buffer()
    buf.connect("changed", lambda b: report(b.get_text(b.get_start_iter(), b.get_end_iter(), True)))

    def on_stdin(*_):
        buf.set_text(json.loads(sys.stdin.readline()))
        return True

    GLib.io_add_watch(0, GLib.IO_IN, on_stdin)
    if kind == "gtk3":
        win = Gtk.Window(title="layoutfix-test")
        win.add(view)
        win.set_default_size(500, 200)
        win.show_all()
        Gtk.main()
    else:

        def activate(a):
            win = Gtk.ApplicationWindow(application=a, title="layoutfix-test")
            win.set_child(view)
            win.set_default_size(500, 200)
            win.present()

        app = Gtk.Application(application_id="layoutfix.test")
        app.connect("activate", activate)
        app.run([])
