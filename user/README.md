# user/ —— 已迁移（架构重构 M1）

应用源码已迁移到仓库根目录的 **`applications/`**（原 `user/mod.rs` → `applications/mod.rs`、
`user/my_led.rs` → `applications/examples/my_led.rs`、`user/example.rs` → `applications/examples/example.rs`）。
本目录仅保留这份迁移说明；新应用写法见 `docs/architecture/application-development.md` 与 `docs/app-writing-guide.md`。
