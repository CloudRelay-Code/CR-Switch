# CR-Code Gateway

CR-Switch bundles a gateway built from the source revision recorded in `source.json`. The archive contains its Rust sources, migrations, embedded assets and upstream notices. The CR-Code gateway derives from Niuma Happy Code and carries its own `LICENSE` and `NOTICE.md`. The desktop installer places both next to the gateway executable in the cr-code directory.

To update the pinned source after committing gateway changes, run this from CR-Switch and review the archive and manifest together.

```sh
python scripts/packages/pin_gateway.py ../CR-Code <commit>
```

The Tauri build verifies the SHA-256 digest and uses the gateway's own locked Rust toolchain. The two checkouts can be developed independently.
