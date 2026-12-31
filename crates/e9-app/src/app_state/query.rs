//! 只读查询工作台交互（E9/E10 查询、分页、钻取与返回）。

use super::*;
impl RootView {
    /// 打开「账号信息」视图。
    pub fn on_query_open_account(&mut self, cx: &mut Context<Self>) {
        self.query.active_view = QueryView::Account;
        cx.notify();
    }

    /// 展开/收起侧边栏分类。
    pub fn on_query_select_category(&mut self, cat: Category, cx: &mut Context<Self>) {
        self.query.toggle_category(cat);
        cx.notify();
    }

    /// 选择查询条目：打开条目并执行首次查询（清除钻取返回栈）。
    pub fn on_query_item_select(
        &mut self,
        item_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        self.query.back_stack.clear();
        self.query.breadcrumb = vec![item.category.title().to_string(), item.title.to_string()];
        self.open_query_item(item, Vec::new(), None, window, cx);
    }

    /// 选择 Select 筛选值（同步选项选中标记）。
    pub fn on_query_select_value(
        &mut self,
        param_index: usize,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let Some(param) = self.query.params.get_mut(param_index) else {
            return;
        };
        let selected = value.clone();
        param.value = value;
        for opt in &mut param.options {
            opt.selected = opt.key == selected;
        }
        cx.notify();
    }

    /// 选择 E10 查询条目：构建参数输入框并按需自动查询（清除钻取返回栈）。
    pub fn on_e10_item_select(
        &mut self,
        ep_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ep) = e9_core::e10::find_endpoint(&ep_id) else {
            return;
        };
        self.query.back_stack.clear();
        self.query.breadcrumb = vec!["E10 查询".to_string(), ep.title.to_string()];
        self.open_e10_item(ep, Vec::new(), None, window, cx);
    }

    /// 打开 E10 查询条目（公共路径：支持侧边栏直选、钻取与返回上级）。
    pub(super) fn open_e10_item(
        &mut self,
        ep: &'static e9_core::e10::E10Endpoint,
        filters: Vec<(String, String)>,
        push_back: Option<QueryBackEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query.reset_result();
        self.query.active_view = QueryView::Query;
        self.query.active_item = Some(ep.id.to_string());
        if let Some(entry) = push_back {
            self.query.back_stack.push(entry);
        }
        self.query
            .set_param_inputs(ep.params, &filters, window, cx);
        self.query.last_filters = filters.clone();
        // 若存在必填参数且尚未填值，则先展示输入框等待用户填写后再点「查询」
        let missing_required = ep.params.iter().any(|p| {
            p.required
                && filters
                    .iter()
                    .find(|(k, _)| k == p.key)
                    .map(|(_, v)| v.trim().is_empty())
                    .unwrap_or(p.default.is_empty())
        });
        if missing_required {
            self.query.status_text = Some("请先填写上方必填参数后点击「查询」。".into());
            cx.notify();
            return;
        }
        self.run_e10_query(ep, filters, cx);
    }

    /// 异步执行 E10 参数化查询（兼容离线快照回放）。
    pub(super) fn run_e10_query(
        &mut self,
        ep: &'static e9_core::e10::E10Endpoint,
        filters: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(env_id) = self.active_env.clone() else {
            return;
        };
        if let Some(snap) = self.offline_snapshots.get(&env_id).cloned() {
            self.query.last_filters = filters;
            self.query.loading = false;
            self.query.status_text = None;
            match snap.query_e10(ep.id) {
                Ok(val) => {
                    self.query.error = None;
                    self.query.raw_json = Some(e9_core::e10::clean_for_ai(&val));
                    if let Some((cols, rows)) = e9_core::e10::extract_table(&val) {
                        let is_empty = rows.is_empty();
                        self.query.total = Some(rows.len() as u64);
                        self.query.columns = cols;
                        self.query.rows = rows;
                        self.query.show_json = is_empty;
                        self.query.json_is_row = false;
                    } else {
                        self.query.show_json = true;
                        self.query.json_is_row = false;
                    }
                }
                Err(e) => {
                    self.query.error = Some(e.to_string().into());
                }
            }
            cx.notify();
            return;
        }
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            self.query.error = Some("当前 E10 环境尚未登录，请先登录。".into());
            cx.notify();
            return;
        };
        self.query.last_filters = filters.clone();
        self.query.loading = true;
        self.query.status_text = Some("正在异步查询 E10 接口…".into());
        self.query.error = None;
        cx.notify();

        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let relogin = Arc::clone(&self.relogin);
        let env_id_for_done = env_id.clone();
        let ep_id_str = ep.id;
        cx.spawn(async move |this, cx| {
            let (result, relogged_account) = cx
                .background_executor()
                .spawn(async move {
                    session::execute_with_auto_relogin(&env, &client, &secrets, &relogin, |c| {
                        e9_core::e10::execute_with_params(c, ep, &filters)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(acc) = relogged_account {
                    if let Some(session) = view.sessions.get_mut(&env_id_for_done) {
                        session.account = Some(acc);
                    }
                    view.sync_mcp_env(&env_id_for_done);
                }
                match &result {
                    Ok(_) => view.mcp_registry.clear_degraded(&env_id_for_done),
                    Err(e) if session::is_transient_error(e) => {
                        view.mcp_registry
                            .mark_degraded(&env_id_for_done, short_conn_error(e));
                    }
                    Err(_) => {}
                }
                if view.active_env.as_deref() != Some(env_id_for_done.as_str())
                    || view.query.active_item.as_deref() != Some(ep_id_str)
                {
                    cx.notify();
                    return;
                }
                view.query.loading = false;
                view.query.status_text = None;
                match result {
                    Ok(val) => {
                        view.query.error = None;
                        view.query.raw_json = Some(e9_core::e10::clean_for_ai(&val));
                        if let Some((cols, rows)) = e9_core::e10::extract_table(&val) {
                            let is_empty = rows.is_empty();
                            view.query.total = Some(rows.len() as u64);
                            view.query.columns = cols;
                            view.query.rows = rows;
                            view.query.show_json = is_empty;
                            view.query.json_is_row = false;
                        } else {
                            let is_code_view = matches!(ep_id_str, "e10.ecode.code" | "e10.form.js");
                            view.query.show_json = !is_code_view;
                            view.query.json_is_row = false;
                        }
                    }
                    Err(E9Error::SessionExpired) => {
                        view.start_session_expired(env_id_for_done, cx);
                    }
                    Err(e) => {
                        view.query.error = Some(e.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 提交查询：收集全部筛选输入，重新首查（page=1、data_key=None）。
    pub fn on_query_submit(&mut self, cx: &mut Context<Self>) {
        let Some(item_id) = self.query.active_item.clone() else {
            return;
        };
        if self
            .active_env_clone()
            .is_some_and(|e| e.system_kind == SystemKind::E10)
        {
            if let Some(ep) = e9_core::e10::find_endpoint(&item_id) {
                let filters = self.query.collect_filters(cx);
                self.run_e10_query(ep, filters, cx);
            }
            return;
        }
        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        let filters = self.query.collect_filters(cx);
        let page_size = self.query.page_size;
        self.run_query(item.id, filters, 1, page_size, None, true, cx);
    }

    /// 重置筛选输入为默认值后重新提交。
    pub fn on_query_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for param in &mut self.query.params {
            match param.kind {
                ParamKind::Select => {
                    let value = if !param.default.is_empty()
                        && param.options.iter().any(|o| o.key == param.default)
                    {
                        param.default.clone()
                    } else {
                        String::new()
                    };
                    for opt in &mut param.options {
                        opt.selected = opt.key == value;
                    }
                    param.value = value;
                }
                ParamKind::Text | ParamKind::Number => {
                    let default = param.default.clone();
                    if let Some(input) = param.input.as_ref() {
                        input.update(cx, |state, cx| {
                            state.set_value(default.clone(), window, cx);
                        });
                    }
                    param.value = default;
                }
            }
        }
        self.on_query_submit(cx);
    }

    /// 翻页（仅 WeaTable：复用 data_key 与 last_filters）。
    pub fn on_query_page(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.query.data_key.is_none() {
            return;
        }
        let Some(item_id) = self.query.active_item.clone() else {
            return;
        };
        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        let filters = self.query.last_filters.clone();
        let page_size = self.query.page_size;
        let data_key = self.query.data_key.clone();
        self.run_query(
            item.id,
            filters,
            page.max(1),
            page_size,
            data_key,
            false,
            cx,
        );
    }

    /// 切换每页条数（夹取到 10/20/50/100）并按新条数重新首查。
    pub fn on_query_page_size(&mut self, size: u32, cx: &mut Context<Self>) {
        const ALLOWED: [u32; 4] = [10, 20, 50, 100];
        let size = ALLOWED
            .iter()
            .copied()
            .min_by_key(|allowed| allowed.abs_diff(size))
            .unwrap_or(20);
        self.query.page_size = size;
        let Some(item_id) = self.query.active_item.clone() else {
            cx.notify();
            return;
        };
        let Some(item) = e9_core::query::find(&item_id) else {
            cx.notify();
            return;
        };
        let filters = self.query.last_filters.clone();
        self.run_query(item.id, filters, 1, size, None, false, cx);
    }

    /// 选中结果行：显示选中行详情 JSON。
    pub fn on_query_select_row(&mut self, row_index: usize, cx: &mut Context<Self>) {
        if row_index >= self.query.rows.len() {
            return;
        }
        self.query.selected_row = Some(row_index);
        self.query.show_json = true;
        self.query.json_is_row = true;
        cx.notify();
    }

    /// 切换「原始 JSON」面板（展示整包响应）；再次点击关闭。
    pub fn on_query_toggle_raw_json(&mut self, cx: &mut Context<Self>) {
        // 等价于 !(show_json && !json_is_row)：当前显示整包时点击关闭，否则切到整包。
        let show = !self.query.show_json || self.query.json_is_row;
        if show {
            self.query.json_is_row = false;
        }
        self.query.show_json = show;
        cx.notify();
    }

    /// 关闭右侧 JSON 面板。
    pub fn on_query_close_json(&mut self, cx: &mut Context<Self>) {
        self.query.show_json = false;
        cx.notify();
    }

    /// 钻取到目标条目：按当前条目声明解析参数并压入返回栈（同时支持 E9 与 E10）。
    pub fn on_query_drill(
        &mut self,
        target_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item_id) = self.query.active_item.clone() else {
            return;
        };
        let Some(row_index) = self.query.selected_row else {
            return;
        };
        let Some(row) = self.query.rows.get(row_index) else {
            return;
        };

        // E10 钻取路径
        if let Some(ep) = e9_core::e10::find_endpoint(&item_id) {
            let Some(drill) = ep.drills.iter().find(|d| d.target == target_id.as_str()) else {
                return;
            };
            let filters =
                e9_core::query::resolve_drill_params(drill, &row.raw, &self.query.last_filters);
            let Some(target_ep) = e9_core::e10::find_endpoint(&target_id) else {
                return;
            };
            let back = QueryBackEntry {
                item_id: ep.id.to_string(),
                title: ep.title.to_string(),
                filters: self.query.last_filters.clone(),
            };
            self.open_e10_item(target_ep, filters, Some(back), window, cx);
            self.query.breadcrumb.push(target_ep.title.to_string());
            return;
        }

        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        let Some(drill) = item.drills.iter().find(|d| d.target == target_id.as_str()) else {
            return;
        };
        let filters =
            e9_core::query::resolve_drill_params(drill, &row.raw, &self.query.last_filters);
        let Some(target) = e9_core::query::find(&target_id) else {
            return;
        };
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let back = QueryBackEntry {
            item_id: item.id.to_string(),
            title: item.title.to_string(),
            filters: self.query.last_filters.clone(),
        };
        self.open_query_item(target, filters, Some(back), window, cx);
        self.query.breadcrumb.push(target.title.to_string());
    }

    /// 返回钻取上一级：恢复其筛选并重新执行（同时支持 E9 与 E10）。
    pub fn on_query_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let Some(entry) = self.query.back_stack.pop() else {
            return;
        };
        if let Some(ep) = e9_core::e10::find_endpoint(&entry.item_id) {
            self.open_e10_item(ep, entry.filters, None, window, cx);
            self.query.breadcrumb.pop();
            if self.query.breadcrumb.is_empty() {
                self.query.breadcrumb.push(entry.title);
            }
            return;
        }
        let Some(item) = e9_core::query::find(&entry.item_id) else {
            return;
        };
        self.open_query_item(item, entry.filters, None, window, cx);
        self.query.breadcrumb.pop();
        // 面包屑为空时以返回条目的标题兜底，保证头部路径始终可读。
        if self.query.breadcrumb.is_empty() {
            self.query.breadcrumb.push(entry.title);
        }
    }

    /// 打开查询条目（公共路径）：busy 检查 → 清结果 → 建筛选输入 → 首查。
    pub(super) fn open_query_item(
        &mut self,
        item: &'static QueryItem,
        filters: Vec<(String, String)>,
        push_back: Option<QueryBackEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        self.query.reset_result();
        self.query.active_view = QueryView::Query;
        self.query.active_item = Some(item.id.to_string());
        if let Some(entry) = push_back {
            self.query.back_stack.push(entry);
        }
        self.query
            .set_param_inputs(item.params, &filters, window, cx);
        self.run_query(item.id, filters, 1, 20, None, true, cx);
        cx.notify();
    }

    /// 统一执行查询：经 `run_env_core` 后台调用 `e9_core::query::execute`。
    // 参数列表由 tech-design §5.8 固定（item/filters/page/page_size/data_key/reset_last）。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_query(
        &mut self,
        item_id: &'static str,
        filters: Vec<(String, String)>,
        page: u32,
        page_size: u32,
        data_key: Option<String>,
        reset_last: bool,
        cx: &mut Context<Self>,
    ) {
        self.query.loading = true;
        self.query.status_text = Some("正在查询…".into());
        self.query.error = None;
        let Some(env_id) = self.active_env.clone() else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("当前没有可用的 OA 环境，请先选择环境并登录。".into());
            cx.notify();
            return;
        };
        if self.is_busy(&env_id) {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let Some(item) = e9_core::query::find(item_id) else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("查询条目不存在，请重新选择。".into());
            cx.notify();
            return;
        };
        if let Some(snap) = self.offline_snapshots.get(&env_id).cloned() {
            if reset_last {
                self.query.last_filters = filters;
                self.query.page_size = page_size;
            }
            let res = snap.query_e9(item_id);
            self.apply_query_outcome(item_id, page.max(1), res, cx);
            cx.notify();
            return;
        }
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("当前环境尚未登录，请先登录。".into());
            cx.notify();
            return;
        };
        if reset_last {
            self.query.last_filters = filters.clone();
            self.query.page_size = page_size;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("当前没有可用的 OA 环境，请先选择环境并登录。".into());
            cx.notify();
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let relogin = Arc::clone(&self.relogin);
        let page = page.max(1);
        let env_id_for_done = env_id.clone();
        cx.notify();
        // 只读查询直接复用 OaClient::clone() 在后台线程异步执行，不移出 sessions、
        // 不阻塞 UI、不影响其他环境或顶部环境切换标签；内置无验证码静默重登与单次重试。
        cx.spawn(async move |this, cx| {
            let (result, relogged_account) = cx
                .background_executor()
                .spawn(async move {
                    session::execute_with_auto_relogin(&env, &client, &secrets, &relogin, |c| {
                        let request = e9_core::query::ExecuteRequest {
                            item,
                            filters: &filters,
                            page,
                            page_size: Some(page_size),
                            data_key: data_key.as_deref(),
                        };
                        e9_core::query::execute(c, &request)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(acc) = relogged_account {
                    if let Some(session) = view.sessions.get_mut(&env_id_for_done) {
                        session.account = Some(acc);
                    }
                    view.sync_mcp_env(&env_id_for_done);
                }
                match &result {
                    Ok(_) => view.mcp_registry.clear_degraded(&env_id_for_done),
                    Err(e) if session::is_transient_error(e) => {
                        view.mcp_registry
                            .mark_degraded(&env_id_for_done, short_conn_error(e));
                    }
                    Err(_) => {}
                }
                if view.active_env.as_deref() == Some(env_id_for_done.as_str()) {
                    view.apply_query_outcome(item_id, page, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 应用查询结果：校验 active_item 防旧响应覆盖；401 → 回登录态；其他错写 error。
    pub(super) fn apply_query_outcome(
        &mut self,
        item_id: &'static str,
        page: u32,
        result: e9_core::Result<QueryOutcome>,
        cx: &mut Context<Self>,
    ) {
        if self.query.active_item.as_deref() != Some(item_id) {
            return;
        }
        self.query.loading = false;
        self.query.status_text = None;
        match result {
            Ok(outcome) => {
                self.query.error = None;
                self.query.columns = outcome.columns;
                self.query.rows = outcome.rows;
                self.query.total = outcome.total;
                self.query.page = if outcome.page == 0 {
                    page
                } else {
                    outcome.page
                };
                self.query.page_size = outcome.page_size;
                self.query.data_key = outcome.data_key;
                self.query.raw_json = Some(outcome.raw);
                self.query.selected_row = None;
                self.query.show_json = false;
                self.query.json_is_row = false;
                if !outcome.conditions.is_empty() {
                    // 条件元数据按组返回；工作台 pending_conditions 只保存字段清单（§5.7/§5.8）。
                    let fields: Vec<e9_core::query::ConditionField> = outcome
                        .conditions
                        .into_iter()
                        .flat_map(|group| group.fields)
                        .collect();
                    self.query.apply_conditions(fields);
                }
            }
            Err(E9Error::SessionExpired) => {
                if let Some(env_id) = self.active_env.clone() {
                    self.start_session_expired(env_id, cx);
                } else {
                    self.query.error = Some(E9Error::SessionExpired.to_string().into());
                }
            }
            Err(other) => {
                self.query.error = Some(other.to_string().into());
            }
        }
    }
}
