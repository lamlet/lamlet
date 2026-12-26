import pytest

from lamlet import ContractError, ValueMismatchError, compile


SOURCE = """$[Import* std]
$[# {render data} {++ {.prefix data} {.name data}}]
$[# answer 42]
"""


def test_document_contracts_are_inspectable() -> None:
    doc = compile(SOURCE, filename="template.lam")
    contract = doc.contract("render")
    assert contract.name == "render"
    assert contract.doc is None
    assert str(contract) == (
        "render : forall a. a has .name : String, a has .prefix : String => Fn([a], String)"
    )
    assert contract.signature.startswith("forall a.")
    assert [c.name for c in doc.contracts()] == ["answer", "render"]
    assert str(doc.contract("answer")) == "answer : Int"


def test_contract_validation_reports_the_failing_path() -> None:
    contract = compile(SOURCE, filename="template.lam").contract("render")
    contract.validate({"prefix": "WBE", "name": "Box", "extra": True})
    with pytest.raises(ContractError) as raised:
        contract.validate({"prefix": "WBE", "name": 3})
    error = raised.value
    assert error.kind == "value"
    assert error.path == "value.name"
    assert error.expected == "String"
    assert error.received == "Int"
    assert error.message is None
    assert error.required_by is not None
    assert error.required_by.file == "template.lam"
    assert error.required_by.line == 2
    assert "contract validation failed" in str(error)


def test_contract_validation_checks_function_arity() -> None:
    contract = compile(
        "$[Import* std]\n$[# {add a b} {+ a b}]\n", filename="add.lam"
    ).contract("add")
    contract.validate(1, 2)
    with pytest.raises(ContractError) as raised:
        contract.validate(1)
    assert raised.value.path == "arguments"
    assert raised.value.expected == "2 arguments"
    assert raised.value.received == "1 argument"


def test_missing_contract_is_a_value_error() -> None:
    with pytest.raises(ValueMismatchError) as raised:
        compile(SOURCE).contract("missing")
    assert "no contract" in str(raised.value)


def test_recursive_contract_cycles_raise_instead_of_overflowing() -> None:
    doc = compile(
        """$[Import* std]
$[Type {Id a} rollId unrollId a]
$[Type Loop rollLoop unrollLoop {Id Loop}]
""",
        filename="loop.lam",
    )
    with pytest.raises(ContractError) as raised:
        doc.contract("unrollLoop").validate(None)
    assert "unfolds without consuming a value" in str(raised.value)


def test_finite_nested_recursive_instantiations_validate() -> None:
    doc = compile(
        """$[Import* std]
$[Type {Id a} rollId unrollId a]
$[# {f x} {+ 1 {unrollId {unrollId x}}}]
""",
        filename="nested.lam",
    )
    contract = doc.contract("f")
    assert "Id(Id(Int))" in contract.signature
    contract.validate(3)
