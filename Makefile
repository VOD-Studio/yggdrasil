# Yggdrasil 构建入口。不带参数的 `make` 只列出常用 target（见 help）。
#
# 模块：
#   mk/assets.mk    生成资源：libs、高亮/KaTeX CSS、站点样式；release 全量 + dev 增量
#   mk/docker.mk    镜像构建和 lint/test/fmt 工具容器
include mk/assets.mk mk/docker.mk

.PHONY: help build build-linux precompress
.PHONY: check-dev-tools
.PHONY: dev test lint fmt fix doc doc-files doc-open doc-release clean

ifeq ($(CI),)
-include Makefile.local
endif
# 单独构建 musl 时兼容原有的 RELEASE_OUT 覆盖。
ifneq ($(origin RELEASE_OUT),undefined)
ifeq ($(filter build test-release,$(MAKECMDGOALS)),)
RELEASE_LINUX_OUT ?= $(RELEASE_OUT)
endif
endif
RELEASE_OUT ?= target/release-dist
RELEASE_LINUX_OUT ?= target/release-dist-linux
RELEASE_DOCS ?= 1

# 裸 `make` 只列出 target，不触发任何构建。
.DEFAULT_GOAL := help

# 在 target 行尾加 `## 说明` 即可出现在 help 里；无说明的是内部构建步骤。
help: ## 列出常用 target
	@awk 'BEGIN { FS = ":.*## " } /^[a-zA-Z0-9_-]+:.*## / { printf "  %-20s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

# ── 宿主工具检查 ───────────────────────────────────────────────
# 检查开发和打包所需的宿主 CLI。
# 在耗时 target 开跑之前尽早失败，并给出可执行的安装提示。
check-dev-tools: ## 检查开发所需的宿主工具
	@missing=0; \
	if ! command -v cargo >/dev/null 2>&1; then \
		echo "error: cargo (Rust toolchain) is required" >&2; \
		echo "  Install: https://rustup.rs" >&2; \
		missing=1; \
	fi; \
	if ! command -v bun >/dev/null 2>&1; then \
		bun_want=$$(sed -n 's/.*"packageManager": *"bun@\([^"]*\)".*/\1/p' libs/package.json); \
		echo "error: bun $${bun_want:+(>= $$bun_want) }is required for frontend libraries in libs/" >&2; \
		echo "  Install: brew install oven-sh/bun/bun | curl -fsSL https://bun.sh/install | bash" >&2; \
		missing=1; \
	fi; \
	if [ "$$missing" -ne 0 ]; then \
		exit 1; \
	fi

# ── release 构建 ───────────────────────────────────────────────
# 主机构建和 musl 构建共用一次资源与文档准备，各自装配并校验发布包。
build: RELEASE_DEST = $(RELEASE_OUT)
build-linux: RELEASE_DEST = $(RELEASE_LINUX_OUT)
build-linux: RELEASE_TARGET := --target x86_64-unknown-linux-musl
ifneq ($(and $(filter build test-release,$(MAKECMDGOALS)),$(filter build-linux,$(MAKECMDGOALS))),)
build: RELEASE_OTHER_DEST = --other-out "$(RELEASE_LINUX_OUT)"
build-linux: RELEASE_OTHER_DEST = --other-out "$(RELEASE_OUT)"
endif
build: ## 完整 release 构建（资源、文档、服务端、装配与压缩）
build-linux: ## 构建 Linux x86_64 musl 发布包
build build-linux: check-dev-tools build-assets
ifeq ($(RELEASE_DOCS),1)
build build-linux: doc-files
build build-linux: RELEASE_DOCS_ARGS = --docs "$(DOC_TARGET_DIR)/doc"
endif
build build-linux:
	@bun scripts/build-release.ts --package --out "$(RELEASE_DEST)" $(RELEASE_TARGET) $(RELEASE_DOCS_ARGS) $(RELEASE_OTHER_DEST)

# 生成 site_fallback 按 Accept-Encoding 协商的 .br 旁车。
precompress:
	@bun scripts/precompress.ts "$(RELEASE_OUT)/public"

# ── 开发 ───────────────────────────────────────────────────────
dev: dev-assets ## 刷新增量资源并启动开发服务
	@YGG_SITE_ROOT="$(CURDIR)/public" SSR_CACHE_SECS=0 cargo run --locked --bin yggdrasil

.PHONY: regression-build test-databases test-browser
regression-build: dev-assets ## 构建隔离浏览器回归使用的应用
	@cargo build --locked --bin yggdrasil

test-databases: ## 在临时 PostgreSQL 中验证文章、笔记和备份，结束后清理
	@bun scripts/regression.ts database

BROWSER_SUITE ?= smoke
test-browser: ## 隔离回归（先 regression-build；BROWSER_SUITE=smoke/auth/public-shell/public-rpc/changelog/writing-guide/admin/notes/backup/runner/slash/lightbox/showcase）
	@bun scripts/regression.ts $(BROWSER_SUITE)

# ── 测试与代码质量 ─────────────────────────────────────────────
test: ## 运行 Rust 与前端测试
	@cargo test
	@cd libs && bun run test

.PHONY: test-release
test-release: build ## 对真实发布包做路由、资源、缓存与滚动更新验收
	@RELEASE_OUT="$(RELEASE_OUT)" bun scripts/test-release.ts

# JS + Rust 一次性检查（不改动文件）。
lint: ## Biome、TypeScript、Clippy、rustfmt 检查（只读）
	@echo "==> Biome check (libs)"
	@cd libs && bun run biome check . && bun run typecheck
	@echo "==> Cargo clippy (Rust)"
	@cargo clippy --all-targets -- -D warnings
	@echo "==> Cargo fmt check (Rust)"
	@cargo fmt -- --check

# JS + Rust 格式化（直接写入文件）。
# fix、docker-fmt、docker-fix 都经由本 target。
fmt: ## Biome format + cargo fmt（写入文件）
	@echo "==> Biome format (libs, 写入文件)"
	@cd libs && bun run format
	@echo "==> Cargo fmt (Rust, 格式化)"
	@cargo fmt

# JS + Rust 自动修复（直接写入文件）。
# 顺序：cargo fix（应用编译器建议，重写代码）→ fmt（Biome + cargo fmt）。
fix: ## cargo fix + Biome format + cargo fmt（写入文件）
	@echo "==> Cargo fix (Rust, 应用编译器建议)"
	@cargo fix --allow-dirty
	@$(MAKE) --no-print-directory fmt

# ── 文档 ───────────────────────────────────────────────────────
# 只生成当前 lib crate 的文档（--no-deps），并包含内部模块与私有项。
#
# 站点化主题：源文件在 rustdoc-theme/。
#   - theme.css（只放 import，模块在 css/）经 Bun 打包后用 rustdoc -e 注入
#     （落到文档根 theme.css）。
#   - 三个 HTML 片段：in-header.html（<head> 末尾，加载 doc-boot.js 同步主题）、
#     before-content.html（站点顶栏）、after-content.html（页脚、手机抽屉、
#     doc-shell.js）。rustdoc 的 --html-* 不改 rustdoc 自身的 HTML。
#   - 两个 JS：doc-boot.js 不打包直接拷贝；js/index.js 由 bun 打成 IIFE
#     （页面里是 /doc/doc-shell.js）。
# 片段按内容 cksum 命名目录（DOC_FRAGMENT_DIR）：片段一变，RUSTDOCFLAGS 就变，
# cargo 会重新生成 HTML。而 cargo 不跟踪 -e 指向文件的内容，所以生成后再把
# theme.css 和两个 JS 复制一次到 target/doc。不设默认主题：主题只由站点顶栏
# 三档（浅色/深色/跟随系统）切换，由 doc-boot.js 写入 rustdoc 的存储键，不再提供 ayu。
# 发布装配直接使用 Cargo 的文档产物。独立执行 make doc 时复制到 DOC_OUT，
# 默认写入 public/doc 供开发站点使用，复制前清空旧输出以免残留已删除的模块。
#
# 额外生成 public/doc/index.html 重定向页：ServeDir 访问目录根时默认返回
# index.html。用 meta refresh + JS 跳转到真正的文档入口 yggdrasil/index.html，
# 这样裸路径 /doc 也能直达文档。
DOC_OUT ?= public/doc
DOC_TARGET_DIR ?= $(or $(CARGO_TARGET_DIR),target)
DOC_THEME_CSS := target/rustdoc-theme.css
DOC_SHELL_JS := target/rustdoc-doc-shell.js
DOC_FRAGMENTS := rustdoc-theme/in-header.html rustdoc-theme/before-content.html rustdoc-theme/after-content.html
DOC_FRAGMENT_DIR = target/rustdoc-fragments/$(shell cat $(DOC_FRAGMENTS) | cksum | cut -d ' ' -f 1)
# 文档始终带 --document-private-items（私有项与公共项一起渲染），公共项文档链接
# 私有实现项（server fn 内部常量、私有工具函数等）是预期行为，放行该 lint；
# 断链与歧义链接仍然告警。
DOC_RUSTDOCFLAGS = -e $(CURDIR)/$(DOC_THEME_CSS) \
	--html-in-header $(CURDIR)/$(DOC_FRAGMENT_DIR)/in-header.html \
	--html-before-content $(CURDIR)/$(DOC_FRAGMENT_DIR)/before-content.html \
	--html-after-content $(CURDIR)/$(DOC_FRAGMENT_DIR)/after-content.html \
	-A rustdoc::private_intra_doc_links

doc-files:
	@mkdir -p target $(DOC_FRAGMENT_DIR)
	@cp $(DOC_FRAGMENTS) $(DOC_FRAGMENT_DIR)/
	@$(CSS_BUILD) rustdoc-theme/theme.css --outfile="$(DOC_THEME_CSS)" --minify
	@bun build rustdoc-theme/js/index.js --outfile $(DOC_SHELL_JS) --format=iife --target=browser --minify
	@RUSTDOCFLAGS="$(DOC_RUSTDOCFLAGS)" cargo doc --locked --target-dir "$(DOC_TARGET_DIR)" --lib --no-deps --document-private-items
	@cp $(DOC_THEME_CSS) "$(DOC_TARGET_DIR)/doc/theme.css"
	@cp rustdoc-theme/doc-boot.js "$(DOC_TARGET_DIR)/doc/doc-boot.js"
	@cp $(DOC_SHELL_JS) "$(DOC_TARGET_DIR)/doc/doc-shell.js"
	@printf '<!DOCTYPE html><html><head><meta charset="utf-8"><meta http-equiv="refresh" content="0;url=yggdrasil/index.html"><title>Redirecting…</title></head><body><script>location.replace("yggdrasil/index.html")</script></body></html>' > "$(DOC_TARGET_DIR)/doc/index.html"

doc: doc-files ## 生成 rustdoc（站点同款主题）到 public/doc/
	@mkdir -p "$$(dirname "$(DOC_OUT)")"
	@rm -rf "$(DOC_OUT)"
	@cp -r "$(DOC_TARGET_DIR)/doc" "$(DOC_OUT)"

doc-release: DOC_OUT = target/doc-dist/doc
doc-release: doc ## 单独装配 /doc 文档与 Brotli 旁车
	@bun scripts/precompress.ts "$(DOC_OUT)"

# 同 doc，生成完自动用浏览器打开。flags 与 doc 相同，缓存是新的，只会打开
# 页面，不会重新生成，也不会覆盖已复制的 theme.css。
doc-open: doc ## 生成 rustdoc 并用浏览器打开
	@RUSTDOCFLAGS="$(DOC_RUSTDOCFLAGS)" cargo doc --locked --target-dir "$(DOC_TARGET_DIR)" --lib --no-deps --document-private-items --open

# ── 清理 ───────────────────────────────────────────────────────
# 只删除已知生成目录；public/ 下的图标、图片等受版本控制的资源必须保留。
clean: ## 清理构建产物与前端依赖
	@cargo clean
	@rm -f public/style.css public/admin.css public/notes.css public/runner.css \
		public/palette.css public/changelog.css public/writing-guide.css public/highlight.css
	@rm -rf public/katex public/doc public/codemirror public/lightbox \
		public/tiptap public/xterm public/yggdrasil-core
	@rm -rf uploads/.cache
	@rm -rf libs/node_modules libs/*/node_modules libs/shared/scripts/node_modules

.PHONY: test-public-performance
test-public-performance: regression-build ## 验证双机缓存、公开页精简数据、归档分页和评论延迟加载
	@bun scripts/test-public-performance.ts

.PHONY: bench-markdown bench-http bench-browser
BENCH_ARGS ?=
bench-markdown: ## Markdown 渲染微基准（criterion；BENCH_ARGS='--save-baseline base' 存基线，'--baseline base' 对比）
	@cargo bench --locked --bench markdown -- $(BENCH_ARGS)

bench-http: ## release 产物 HTTP 宏基准（先 make build；BENCH_TARGETS=目录A,目录B 做 A/B，变量见脚本头注释）
	@bun scripts/bench-http.ts

bench-browser: ## release 产物移动浏览器基准（可用 BENCH_TARGETS 指定单产物或两个 A/B 产物）
	@taskset -c "$${BENCH_CLIENT_CPUS:-6,7,14,15}" bun scripts/bench-http.ts --browser
