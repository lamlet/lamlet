"""Check generated Lamlet source and render it as text."""

import lamlet

GENERATED = """$[Import* std]
$[# {double n} {* n 2}]
The answer is ${double 21}.
"""

document = lamlet.compile(GENERATED, filename="generated.lam")
print(document.render(), end="")
