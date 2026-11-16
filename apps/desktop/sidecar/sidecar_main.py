"""Entry point for the frozen `ttucs serve` sidecar.

PyInstaller analyses this module instead of the console script so the bundle
contains exactly the `ttucs` package and its dependencies, with `serve`
importable as a subcommand.
"""

from ttucs.cli import main

if __name__ == "__main__":
    main()
