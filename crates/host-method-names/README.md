# `portal-jit-host-names`

`portal-jit-host-names` is a small `no_std + alloc` library for emitting
host-property accesses in generated JavaScript. It lets a code generator and a
property-mangled host agree on a name scheme without retaining a map lookup or
an indirection layer in the generated program's hot path.

The crate deliberately knows no WSDOM, Vane, or Jade ABI names. Each consumer
owns its semantic-key type and implements `Display` to provide canonical
spellings.

## Core API

```rust
use core::fmt::Display;
use portal_jit_host_names::{
    CanonicalHostMethodNames, HostMethodNames, PropertyAccess,
};

#[derive(Copy, Clone)]
enum HostMethod { Read }

impl Display for HostMethod {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("read")
    }
}

let member = CanonicalHostMethodNames.property(HostMethod::Read)?;
assert_eq!(member.call("host", "value"), "host.read(value)");
# Ok::<(), portal_jit_host_names::MissingHostMethod>(())
```

`HostMethodNames<Input>` resolves an `Input: Display` into an associated
`PropertyAccess`. `PropertyAccess::on` and `PropertyAccess::call` render the
access safely: valid identifier names use dot notation, while other keys use
an escaped string-literal computed access (for example,
`host["not-a-name"]`). Never concatenate a mapped key into JavaScript source
directly.

## Choosing a scheme

- **`CanonicalHostMethodNames`** is zero-sized and uses the input's displayed
  spelling. It is the default for consumers and preserves direct property
  access such as `tenant.get(...)`.
- **`MappedHostMethodNames`** holds an opt-in canonical-key-to-host-key map.
  It returns `MissingHostMethod` for absent entries. Consumers must validate
  their complete, consumer-owned ABI inventory before source generation.

Name resolution happens while source is generated. The emitted JavaScript
contains the resolved direct/computed member expression only; it does not
contain this trait, a map, or a runtime resolver.

## Consumer responsibilities

A consumer should:

1. Define its own semantic enum and canonical `Display` implementation.
2. Validate every key in its ABI inventory before compiling a body.
3. Thread the chosen resolver through every source-producing tier.
4. Configure the host object with the exact same complete mapping.

A mapping is build metadata, not untrusted JavaScript. It is still rendered
through the safe property encoder so non-identifier names cannot inject source.