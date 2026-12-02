# Syntra Intermediate Representation (SIR)

Syntra Intermediate Representation (SIR) is an explicit, SSA-like intermediate representation defined in `crates/sir/`. SIR sits between the AST type-checker and the native/interpreter backends, providing a canonical form for verification and optimization.

---

## 🎯 SIR Design Principles

* **Explicit Control Flow:** Structured control flow (`if`, `while`, `for`) is lowered into explicit basic blocks with conditional branch (`BrIf`) and unconditional jump (`Jmp`) instructions.
* **SSA-Style Register Operands:** Computations use virtual registers (`%v0`, `%v1`, `%v2`) with explicit assignments.
* **Verification:** SIR runs structural, control-flow, and selected type checks before later compiler stages. The verifier is incomplete and does not establish memory safety or ownership.

---

## Verifier Coverage and Limits

The SIR verifier (`syntra_sir::verifier`) checks register definitions and instruction ordering, selected operand/result types, and some control-flow edge contracts. Its checks are incomplete:

* **SIR-001 remains partially open:** host regressions cover same-block ordering, cross-block dominance, and branch/guard edge arity and types, but operation-specific operand/result contracts remain incomplete. The verifier must not be treated as a proof that all SIR is valid.
* **Memory domains are not verified:** `MemoryDomain` allocation tags are metadata consumed by later compiler stages. SIR does not check moves, borrows, lifetimes, or cross-domain isolation.
* **Block structure is represented explicitly:** each `BasicBlock` stores a terminator separately from its instruction list. This representation does not add ownership or lifetime guarantees.

The current verifier result is a partial structural check, not a general safety certificate.

---

## 📋 Lowered SIR Example

Consider this Syntra source code:
```syntra
func compute(int a, int b): int {
    int result = a * 2 + b;
    return result;
}
```

Lowered into SIR text format:
```sir
module Main {
    func compute(%arg0: int, %arg1: int): int {
      bb0:
        %v0 = const.int 2
        %v1 = mul %arg0, %v0
        %v2 = add %v1, %arg1
        ret %v2
    }
}
```

You can inspect the lowered SIR representation of any program using:
```bash
syn sir examples/hello.syn
```
