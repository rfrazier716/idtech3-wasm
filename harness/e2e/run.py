#!/usr/bin/env python3
"""Run end-to-end scenarios: run.py <game> [scenario ...]."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from framework.runner import main  # noqa: E402

sys.exit(main())
