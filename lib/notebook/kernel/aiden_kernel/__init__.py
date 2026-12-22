"""Aiden's notebook kernel: a stdlib-only Python kernel driven over pipes.

Aiden starts ``python -u -m aiden_kernel`` and talks newline-delimited JSON
over the process's original stdin and stdout (see ``protocol``). The kernel
runs notebook cells with IPython's syntax and display conventions without
IPython, ipykernel or ZMQ.
"""

__version__ = "1"
