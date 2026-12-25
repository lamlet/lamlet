"""Compile-time parameters supplied through a Python native.

Run from this directory: python native_parameters.py
"""

from pathlib import Path

import lamlet

interface = Path(__file__).with_name("native_interface.lam").read_text()
source = """$[Import* app_config]
$[# LIMIT [% {limit}]]
The limit is $LIMIT.
"""

engine = lamlet.Engine()
engine.add_package("app_config", interface, exports=["limit"])
engine.add_native("app.config/limit", lambda ctx: ctx.input("limit"))
doc = engine.compile(source, compile_inputs={"limit": 41})
print(doc.render(), end="")
