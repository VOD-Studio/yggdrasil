# 页面转场浏览器回归

`test-view-transitions.ts` 使用真实 Chromium 核对页面转场。目标站点需要文章、标签和笔记样例。默认使用本地开发站点，也可以由 `test-public-performance.ts` 在隔离数据库中生成数据并运行。

```sh
VT_BASE=http://127.0.0.1:8080 bun scripts/test-view-transitions.ts
VT_BASE=http://127.0.0.1:8080 bun scripts/test-view-transitions.ts index
```

可用场景

- `public` 和 `index` 检查首页、归档、标签、搜索和文章的双向标题过渡、返回滚动、筛选及目录锚点。公共页还检查快速导航、主题切换和临时共享元素的清理。
- `mobile`、`reduced` 和 `unsupported` 检查 390 px 视口、减少动态效果、缺少同文档动画 API 时的交互。
- `share` 检查文章直开与站内进入时的分享元信息一致。
- `slow` 和 `prefetch` 检查笔记筛选慢响应的取消，以及恢复默认筛选时复用已渲染列表。
- `chunk` 延迟图鉴脚本，检查目录随 HTML 可见，脚本到达后筛选和返回正常。
- `admin` 使用隔离测试管理员登录，检查后台外壳、文章预览、列表状态、退出和注册入口。

`VT_SEARCH_QUERY`、`VT_TAG_PATH` 和 `VT_TOC_POST_PATH` 可指定测试数据。后台用例还需 `VT_ADMIN_USERNAME` 和 `VT_ADMIN_PASSWORD`。目标地址应与服务器的 `APP_BASE_URL` 同源，以通过表单写入的 CSRF 校验。默认执行全部场景，调试时可设置 `VT_DEBUG=1`。
