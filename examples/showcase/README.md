# Noctivue showcase

| Folder | What it is | Runs? |
|---|---|---|
| `snippets/` | Older syntax examples; pending controlled migration | yes: `noct run` |
| `order_desk/` | Redesigned syntax example: `archetype`, `state`, `derive`/`shift`, `route`, `Result`, and default-public module APIs | yes: `noct run` or `noct run-vm` |
| `vision/` | The image style: the transcribed snippets and the same order desk written that way | no, design sketches only |

`order_desk/` produces matching output with the interpreter and NIR VM.
Native `noct build` has not been tested for these examples.
Run each project from its own folder.
