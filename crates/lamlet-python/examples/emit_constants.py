"""Emit target-language constants from a checked Lamlet generator."""

import lamlet

SOURCE = """$[Import* std]
$[# {emit name n} f"{const $name = ${+ n 1};}"]
"""

document = lamlet.compile(SOURCE, filename="constants.lam")
instance = document.instance()
print(instance.call("emit", "LIMIT", 41))
print(instance.call("emit", "SIZE", 255))
