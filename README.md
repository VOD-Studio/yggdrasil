# Yggdrasil

![CI](https://github.com/DefectingCat/yggdrasil/actions/workflows/ci.yml/badge.svg)

自托管博客、内容管理系统与知识笔记站。Axum 与 Askama 在服务端直接输出 HTML，按需加载 TypeScript 交互与编辑器。

在线实例：<https://rua.plus>

![Yggdrasil 首页](docs/images/screenshot-home.png)

## 特性

- **写作**：Tiptap 富文本编辑器，支持脚注、任务列表、数学公式与 Mermaid；服务端以 pulldown-cmark、syntect、KaTeX 渲染。
- **笔记与知识库**：随记、主题笔记与公开版 / 知识库版本，详见 [MCP 笔记管理](#mcp-笔记管理)。
- **MCP**：内置 MCP 服务器（`POST /mcp`），AI 客户端可检索文章并按作用域管理内容，详见 [写作与 MCP 使用指南](public/skills/yggdrasil-writing/SKILL.md)。
- **代码沙箱**：文章内 `runnable` 代码块与 `/admin/runner` 在隔离 Docker 容器中运行 Python / Node / Go / Rust / Bun，SSE 实时回显。
- **运维**：数据库状态、服务器监控、SQL 控制台、数据导出与 `pg_dump` 备份恢复。
- **性能与安全**：服务端 HTML 与 moka 多级缓存；Argon2、CSRF 防护、按 IP 限流。
- **外观**：陶土橙暖调明暗双主题，系统字体与 Lucide 图标，响应式布局。

## 技术栈

Rust · Axum · Askama · TypeScript · PostgreSQL · Bun workspace（Tiptap / CodeMirror / xterm.js）· merman（服务端 Mermaid）· bollard

## 快速开始

准备 Rust 与 Bun。复制 `.env.example` 为 `.env`，将 `DATABASE_URL` 指向开发用 PostgreSQL，再运行以下命令。

```sh
make dev     # 增量构建前端资源并启动开发服务
make test    # Rust 与前端测试
make lint    # Biome / TypeScript / Clippy / rustfmt
make build   # 发布构建
```

`make dev` 默认监听 `http://127.0.0.1:8080`。直接运行 `make` 可列出全部目标，包括 `make docker-test` 和 `make docker-lint` 等一次性工具命令。

发布按 `libs/bun.lock` 冻结安装打包与类型检查所需依赖，开发和 CI 则安装完整工作区依赖。

发布目录包含 `server` 和 `public/`，静态文件由内容清单定版。默认发布包含 `/doc/`。如果要把文档和应用分开发布，本地用 `make build RELEASE_DOCS=0` 构建应用，用 `make doc-release` 把文档和 Brotli 旁车装配到 `target/doc-dist/doc/`。使用 Docker 时，`app` 目标构建应用镜像，`rustdoc` 目标导出文档。

`make build` 默认输出到 `target/release-dist`，`make build-linux` 默认输出到 `target/release-dist-linux`。可分别用 `RELEASE_OUT` 和 `RELEASE_LINUX_OUT` 指定目录，单独执行 `make build-linux` 时也支持 `RELEASE_OUT`。同一次 `make -j2 build build-linux` 共享资源和文档构建，各发布目录在对应产物完成校验后更新。

```sh
docker buildx build --target app --load -t yggdrasil .
docker buildx build --target rustdoc --output type=local,dest=target/doc-dist .
```

独立部署时，让站点的同源 `/doc/` 路径指向导出的文档目录，关于页和文档内的站点链接即可继续使用。

CI 的发布验收阶段通过 `bun scripts/check-build.ts` 执行完整 `make build`：构建退出失败，或标准输出/错误输出出现 warning、WARN、error、`(!)` 等诊断时均阻断发布，即使工具返回成功也不放行；检查前会去除 ANSI 颜色码。可在本地运行同一命令，完整原始日志写入 `target/build.log`，CI 无论成功失败都会上传。

`scripts/` 中的 JavaScript 工具已统一为 Bun TypeScript，直接运行 `bun scripts/<name>.ts`；测试文件使用 `bun test scripts/check-build.test.ts`。先在 `libs/` 执行 `bun install --frozen-lockfile`，然后可用 `cd libs && bun run typecheck:scripts` 单独做严格类型检查；`bun run typecheck`、`make lint` 与 CI 也包含此检查。现有 Bash／Fish 运维脚本保持原运行方式。

`make clean` 会删除编译产物、生成的浏览器资源和前端依赖，保留受版本控制的静态资源与上传原文件。

## MCP 笔记管理

笔记权限独立于文章的 `read` / `write` / `admin` 作用域。创建、编辑及以下状态操作均要求 `notes_write`，并受令牌的笔记本范围限制；文章 `admin` 权限不能代替笔记授权。已有笔记写入令牌也可调用这些状态工具，不需要重新签发。

| 工具 | 操作 |
| --- | --- |
| `publish_note` | 公开当前工作稿，或将公开版更新到当前工作稿 |
| `unpublish_note` | 撤回公开版，设为私密，保留知识库收录版 |
| `include_note_in_knowledge` | 将当前工作稿收录到 AI 知识库，或更新已有收录版，不改变公开状态 |
| `exclude_note_from_knowledge` | 移出 AI 知识库，不改变公开状态或删除工作稿 |

四个工具均传入 `note_id` 和 `expected_version`。操作前用 `get_note({"note_id": 123, "draft": true})` 读取当前工作稿版本及 `published_version`、`knowledge_version`；版本不一致时操作被拒绝，需重新读取。公开、收录会包含当前工作稿尚未发布的修改，应仅在用户明确要求时调用。创建和编辑仍只保存工作稿，不自动公开或收录。

状态工具返回当前工作稿、公开版、收录版的版本号，以及后台地址与可选公开地址。私密收录内容仍需知识库读取授权，收录不等于公开；回收站、他人或令牌笔记本范围外的笔记不能操作。

## 生产部署

必须前置反向代理（nginx / Caddy）终结 TLS，并配置：

- `APP_BASE_URL`：CSRF 可信来源
- `COOKIE_SECURE=true`
- `TRUSTED_PROXY_COUNT`：X-Forwarded-For 中真实客户端 IP 右侧的段数，不等于代理层数。直连填 0；单层反代用 `$remote_addr` 覆盖 XFF 并设置 `X-Real-IP` 时填 1；CDN + 源站反代（都追加 XFF）填 1 而非 2。设大会信任伪造 IP 绕过限流；源站还须只接受上游代理回源，否则直连源站同样可伪造

容器监听 `127.0.0.1:3000`，探针为 `/healthz`（存活）与 `/readyz`（就绪）。

构建并推送镜像到 `hub.rua.plus`：

```fish
docker login hub.rua.plus
fish scripts/push-docker.fish          # 默认 dev：yggdrasil:<版本>-dev
fish scripts/push-docker.fish release  # 正式镜像：yggdrasil:<版本>
```

两个模式都构建当前源码，不会自动检出 Git tag，也不会更新 `latest`。版本默认取最近 Git tag，可用 `YGG_VERSION` 覆盖；默认推送 `linux/amd64,linux/arm64`，可用 `PLATFORMS` 覆盖。国内依赖镜像默认开启，`CN_MIRROR=false` 可关闭；包含 arm64 时会通过特权容器安装 arm64 模拟支持。更多用法见 `fish scripts/push-docker.fish --help`。

生产环境 xun / lxq 双机主备，rua 独立监控和加密备份。流复制、文件同步、EdgeOne 回源鉴权、故障切换与回切见 [docs/双机主备](docs/双机主备/README.md)。

## 性能基准

- `make bench-markdown` 使用四篇真实语料测量 Markdown 热态渲染。用 `BENCH_ARGS='--save-baseline base'` 保存基线，然后用 `BENCH_ARGS='--baseline base'` 对比。
- `make bench-http` 测量 HTML 热缓存、绕过缓存的 SSR、笔记及笔记本分页、笔记本排序、检索、标签保存和失效后的并发回填。笔记、检索和写入场景同时记录响应体积和相关 SQL 调用次数。排序基准在 100、4,096 和 8,192 篇笔记的笔记本中交换相邻项，并测量 4,096 篇笔记的整本反转，每次都核对数据库保存的顺序。
- `BENCH_ONLY='^(search|markdown) '` 测量不同搜索词的独立查询、16 个请求同时首次搜索同一关键词，以及修改含 Mermaid 图表的文章时的保存耗时。
- `make bench-browser` 在 390 px 移动 Chromium 上模拟 150 ms 延迟、1.6 Mbit/s 下行和 4 倍 CPU 降速，采集首页、文章、笔记流和笔记本的 TTFB、FCP、LCP、水合耗时及传输量。每轮先使用新浏览器上下文，再在同一上下文用新页面复测 HTTP 缓存。

HTTP 和浏览器基准使用 `make build` 的发布产物、临时 PostgreSQL 和合成数据。固定到达率场景使用 oha 1.16.0，浏览器可在 `libs/` 下运行 `bun run playwright install chromium` 安装。两者都支持同机 A/B，原始样本和汇总会写入 `target/bench/`。

```sh
BENCH_TARGETS=target/bench-base,target/release-dist make bench-http
BENCH_TARGETS=target/bench-base,target/release-dist BENCH_ONLY='^reorder ' make bench-http
BENCH_TARGETS=target/bench-base,target/release-dist BENCH_ONLY='^/notes' make bench-browser
BENCH_ROUNDS=1 BENCH_ONLY='^(notes|search|write|cold) ' make bench-http
```

默认 12 轮。单轮适合冒烟验证，A/B 至少需要 6 个有效配对才会计算显著性。HTTP 可用 `BENCH_RATES_FROM` 复用速率，独立复测时沿用相同的场景筛选、夹具和 CPU 分组。CPU 分组和其余参数见 [脚本头部](scripts/bench-http.ts)。

`bun scripts/bench-viewport-prefetch.ts <旧版 Core JS> <新版 Core JS>` 用 390 px 的 Chromium 视口对比阅读进度文字更新和插入链接时的预取查找开销。结果仅计入 DOM 变更回调与链接扫描的主线程时间，原始样本写入 `target/bench/`。

## 目录

```text
src/
  web/                     Axum 页面处理函数与模板数据
  api/                     HTTP 接口、协议适配与现有服务
  notes/                   公开页、后台与 MCP 共用的笔记和笔记本规则
  mcp/                     MCP 工具与授权
  db/                      PostgreSQL 连接与迁移执行
templates/
  layouts/                 文档与页面外壳
  pages/                   公开页面及局部模板，按功能归组
  admin/                   后台页面及局部模板，按功能归组
  components/              跨页面复用的模板宏和片段
styles/                    样式源文件，由根目录的两个 CSS 入口导入
libs/                      Bun 工作区，包含站点脚本及按需加载的浏览器库
  yggdrasil-core/src/      pages/、admin/、shell/ 与 shared/ 的交互源码
migrations/                SQL 迁移，服务启动时执行
scripts/                   构建、回归、基准和运维入口
docker/                    代码运行器镜像
docs/                      设计、开发与部署文档
```

`public/` 是 `make dev` 使用的资源根。仓库跟踪其中的图标、图片和公开技能文档，构建生成的 JS、CSS、字体副本和 rustdoc 由 Git 忽略。[页面脚本清单](libs/yggdrasil-core/entries.json) 由 Vite 构建与 Rust 静态资源登记共用。

`make build` 将配套的 `server`、`public/`、资源清单和 Brotli 旁车装配到 `target/release-dist/`。运行时上传原文件存放在独立的 `uploads/`，由部署配置单独持久化。

## 文档

- [更新日志](CHANGELOG.md)
- [贡献者约定](AGENTS.md)
