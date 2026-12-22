"""matplotlib's inline backend (``MPLBACKEND=module://aiden_kernel.mpl_backend``).

Mirrors matplotlib-inline: figures render with Agg; ``plt.show()`` displays
every open figure and closes them; after each cell the kernel calls
``flush_figures`` so figures created or drawn by the cell appear at its end,
except those ``print`` already showed.
"""

import matplotlib
from matplotlib import pyplot as _pyplot  # noqa: F401  (pyplot owns the figure registry)
from matplotlib._pylab_helpers import Gcf
from matplotlib.backend_bases import FigureManagerBase
from matplotlib.backends.backend_agg import FigureCanvasAgg
from matplotlib.figure import Figure

from aiden_kernel import display as _display
from aiden_kernel import media

FigureCanvas = FigureCanvasAgg
FigureManager = FigureManagerBase

_to_draw = []
_draw_called = False
# Figures ``print`` showed during the cell; ones changed since are shown again.
_printed = set()


def _show_figure(figure):
    data, metadata = _display.figure_data(figure, _display.InlineBackend.figure_formats)
    if not data:
        return
    data[media.TEXT_PLAIN] = repr(figure)
    _display.publish(data, metadata)


def new_figure_manager(num, *args, FigureClass=Figure, **kwargs):
    """A manager for a new figure."""
    return new_figure_manager_given_figure(num, FigureClass(*args, **kwargs))


def new_figure_manager_given_figure(num, figure):
    """A manager for ``figure``; in interactive mode the figure is shown at the end of the cell."""
    global _draw_called
    manager = FigureManagerBase(FigureCanvasAgg(figure), num)
    if matplotlib.is_interactive():
        _to_draw.append(figure)
        _draw_called = True
        figure.show = lambda *args: _show_figure(figure)
    return manager


def printed(figure):
    """``print(figure)`` showed it: the end of the cell doesn't show it again
    unless it changes (goes stale) after."""
    figure.stale = False
    _printed.add(figure)


def show(close=None, block=None):
    """Displays every open figure, then closes them (unless ``close`` is False)."""
    _show_open(close)


def _show_open(close, skip=()):
    global _to_draw, _draw_called
    if close is None:
        close = _display.InlineBackend.close_figures
    try:
        for manager in Gcf.get_all_fig_managers():
            if manager.canvas.figure not in skip:
                _show_figure(manager.canvas.figure)
    finally:
        _to_draw = []
        _draw_called = False
        if close and Gcf.get_all_fig_managers():
            matplotlib.pyplot.close("all")


def draw_if_interactive():
    """Marks the active figure to be shown at the end of the cell."""
    global _draw_called
    manager = Gcf.get_active()
    if manager is None:
        return
    figure = manager.canvas.figure
    if not hasattr(figure, "show"):
        figure.show = lambda *args: _show_figure(figure)
    if not matplotlib.is_interactive():
        return
    try:
        _to_draw.remove(figure)
    except ValueError:
        pass
    _to_draw.append(figure)
    _draw_called = True


def flush_figures():
    """Shows what the cell drew: every open figure when figures close after
    each cell, else the figures it drew."""
    global _to_draw, _draw_called, _printed
    skip = {figure for figure in _printed if not figure.stale}
    _printed = set()
    if not _draw_called:
        return
    try:
        if _display.InlineBackend.close_figures:
            _show_open(True, skip)
            return
        active = {manager.canvas.figure for manager in Gcf.get_all_fig_managers()}
        for figure in [f for f in _to_draw if f in active and f not in skip]:
            _show_figure(figure)
    finally:
        _to_draw = []
        _draw_called = False


def activate():
    """``%matplotlib inline``: this backend, interactive mode on."""
    if matplotlib.get_backend() != "module://aiden_kernel.mpl_backend":
        matplotlib.pyplot.switch_backend("module://aiden_kernel.mpl_backend")
    matplotlib.interactive(True)
    for key, value in _display.InlineBackend.rc.items():
        matplotlib.rcParams[key] = value


matplotlib.interactive(True)
