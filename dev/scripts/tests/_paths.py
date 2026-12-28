"""Puts dev/scripts on sys.path so a test can import the script modules it covers."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
