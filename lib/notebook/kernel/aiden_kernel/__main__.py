"""Entry point: ``python -u -m aiden_kernel [--figure-format png|retina|svg]``."""

import sys

from aiden_kernel.kernel import main

if __name__ == "__main__":
    main(sys.argv[1:])
