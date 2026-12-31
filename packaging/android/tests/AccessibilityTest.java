package org.springhill.clannadremake;

import android.view.View;
import android.view.accessibility.AccessibilityNodeInfo;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import org.springhill.clannadremake.AccessibilityHost.ActionRouter;
import org.springhill.clannadremake.AccessibilityHost.ActivationPolicy;
import org.springhill.clannadremake.AccessibilityHost.HitTester;
import org.springhill.clannadremake.AccessibilityHost.Json;
import org.springhill.clannadremake.AccessibilityHost.LivePolicy;
import org.springhill.clannadremake.AccessibilityHost.Snapshot;
import org.springhill.clannadremake.AccessibilityHost.VirtualIds;

/**
 * 无障碍内核的宿主机单测。只跑 {@code AccessibilityHost} 里不依赖 Android 运行时的部分：
 * 激活判定、快照解析与稳定虚拟 id、物理坐标命中、动作路由、播报通路。
 */
public final class AccessibilityTest {
    private static void expect(boolean condition, String what) {
        if (!condition) throw new AssertionError(what);
    }

    private static void expectEquals(long actual, long expected, String what) {
        if (actual != expected) {
            throw new AssertionError(what + "：期望 " + expected + "，实际 " + actual);
        }
    }

    // ── 节点 id：与 src/a11y/ids.rs 的 [work:4][view:8][layer:4][kind:8][key:40] 同构 ──
    private static final long KEY_MASK = 0xFFFFFFFFFFL;

    private static long id(int work, int view, int layer, int kind, long key) {
        return ((long) work << 60) | ((long) view << 52) | ((long) layer << 48)
                | ((long) kind << 40) | key;
    }

    private static final long ROOT = id(0, 31, 0, 0, 0);
    private static final long LINE = id(0, 1, 2, 1, 9);
    private static final long ANNOUNCER = id(0, 1, 4, 2, 0);
    private static final long GROUP = id(0, 1, 1, 5, 2);
    private static final long PREV_PAGE = id(0, 1, 6, 13, 3);
    private static final long NEXT_PAGE = id(0, 1, 6, 13, 4);
    /** 两个节点的低 32 位刻意相同：直接 (int) 截断会撞成同一个虚拟 id。 */
    private static final long ITEM_A = id(0, 1, 2, 6, 0x0000000001L);
    private static final long ITEM_B = id(0, 1, 2, 6, 0x0100000001L);
    /** 超过 2^53：走 JSON 数字会丢精度。 */
    private static final long HUGE = id(2, 1, 2, 6, KEY_MASK);
    private static final long ORPHAN = id(0, 1, 3, 4, 77);
    private static final long SELF_LOOP = id(0, 1, 3, 4, 78);
    private static final long OVERLAY = id(0, 24, 5, 11, 1);
    private static final long CHOICE_1 = id(0, 24, 3, 7, 1);
    private static final long CHOICE_2 = id(0, 24, 3, 7, 2);
    private static final long DEGENERATE = id(0, 24, 3, 4, 90);
    private static final long INVERTED = id(0, 24, 3, 4, 91);

    private static String escape(String text) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"': out.append("\\\""); break;
                case '\\': out.append("\\\\"); break;
                case '\n': out.append("\\n"); break;
                case '\r': out.append("\\r"); break;
                case '\t': out.append("\\t"); break;
                case '\b': out.append("\\b"); break;
                case '\f': out.append("\\f"); break;
                default:
                    if (c < 0x20) out.append(String.format("\\u%04x", Integer.valueOf(c)));
                    else out.append(c);
            }
        }
        return out.toString();
    }

    /** 快照节点构造器：只输出 Rust 真的会用到的字段。 */
    private static final class N {
        private final StringBuilder out;
        private final List<String> customs = new ArrayList<>();

        N(long nodeId) {
            out = new StringBuilder("{\"id\":\"").append(nodeId).append('"');
        }

        N role(String v) { return str("role", v); }
        N label(String v) { return str("label", v); }
        N value(String v) { return str("value", v); }
        N desc(String v) { return str("desc", v); }
        N lang(String v) { return str("lang", v); }
        N live(String v) { return str("live", v); }
        N modal(boolean v) { return raw("modal", String.valueOf(v)); }
        N disabled(boolean v) { return raw("disabled", String.valueOf(v)); }
        N selected(Boolean v) { return v == null ? this : raw("selected", String.valueOf(v)); }
        N toggled(Boolean v) { return v == null ? this : raw("toggled", String.valueOf(v)); }
        N pos(Integer v) { return v == null ? this : raw("pos", String.valueOf(v)); }
        N size(Integer v) { return v == null ? this : raw("size", String.valueOf(v)); }

        N bounds(int[] v) {
            if (v == null) return this;
            return raw("bounds", "[" + v[0] + "," + v[1] + "," + v[2] + "," + v[3] + "]");
        }

        N children(long... v) {
            StringBuilder list = new StringBuilder("[");
            for (int i = 0; i < v.length; i++) {
                if (i > 0) list.append(',');
                list.append('"').append(v[i]).append('"');
            }
            return raw("children", list.append(']').toString());
        }

        N actions(String... v) {
            StringBuilder list = new StringBuilder("[");
            for (int i = 0; i < v.length; i++) {
                if (i > 0) list.append(',');
                list.append('"').append(escape(v[i])).append('"');
            }
            return raw("actions", list.append(']').toString());
        }

        N custom(int customId, String text) {
            customs.add("{\"id\":" + customId + ",\"label\":\"" + escape(text) + "\"}");
            return this;
        }

        String json() {
            if (!customs.isEmpty()) {
                out.append(",\"custom\":[");
                for (int i = 0; i < customs.size(); i++) {
                    if (i > 0) out.append(',');
                    out.append(customs.get(i));
                }
                out.append(']');
            }
            return out.append('}').toString();
        }

        private N str(String key, String v) {
            out.append(",\"").append(key).append("\":\"").append(escape(v)).append('"');
            return this;
        }

        private N raw(String key, String v) {
            out.append(",\"").append(key).append("\":").append(v);
            return this;
        }
    }

    private static String frame(long root, Long focus, boolean modal, int view, String title, String... nodes) {
        StringBuilder out = new StringBuilder("{\"root\":\"").append(root).append('"');
        if (focus != null) out.append(",\"focus\":\"").append(focus).append('"');
        out.append(",\"modal\":").append(modal);
        out.append(",\"view\":").append(view);
        out.append(",\"title\":\"").append(escape(title)).append('"');
        out.append(",\"nodes\":[");
        for (int i = 0; i < nodes.length; i++) {
            if (i > 0) out.append(',');
            out.append(nodes[i]);
        }
        return out.append("]}").toString();
    }

    /** 阅读页：窗口根 → 正文 + 门控播报器 + 列表（上一窗 / 两条 / 下一窗）。 */
    private static String readingFrame(String itemLabel) {
        return frame(ROOT, Long.valueOf(ITEM_A), false, 1, "阅读",
                new N(ROOT).role("window").label("阅读").children(LINE, ANNOUNCER, GROUP).json(),
                new N(LINE).role("label").value("早上好。").lang("zh-Hans").live("off").json(),
                new N(ANNOUNCER).role("status").value("早上好。").live("polite").json(),
                new N(GROUP).role("list").label("时间线")
                        .children(PREV_PAGE, ITEM_A, ITEM_B, NEXT_PAGE).json(),
                new N(PREV_PAGE).role("button").label("上一窗")
                        .actions("scroll_up").bounds(new int[]{100, 600, 300, 660}).json(),
                new N(ITEM_A).role("list_item").label(itemLabel).value("去食堂")
                        .pos(Integer.valueOf(24)).size(Integer.valueOf(7010))
                        .actions("click").bounds(new int[]{100, 100, 1280, 160})
                        .custom(10, "重听这一句的配音")
                        .custom(11, "从这一句继续")
                        .custom(12, "收藏这一句")
                        .json(),
                new N(ITEM_B).role("list_item").label("第 26 项").value("去图书馆")
                        .pos(Integer.valueOf(25)).size(Integer.valueOf(7010))
                        .actions("click").bounds(new int[]{100, 160, 1280, 220}).json(),
                new N(NEXT_PAGE).role("button").label("下一窗")
                        .actions("scroll_down").bounds(new int[]{100, 660, 300, 720}).json());
    }

    private static String readingFrame() {
        return readingFrame("第 25 项");
    }

    /** 模态弹窗：整屏浮层 + 两个分支按钮，外加两个退化边界与一个不可达节点。 */
    private static String hitFrame() {
        return frame(ROOT, Long.valueOf(CHOICE_1), true, 24, "确认",
                new N(ROOT).role("window").label("确认").children(OVERLAY, SELF_LOOP).json(),
                new N(OVERLAY).role("group").label("确认弹窗").modal(true)
                        .bounds(new int[]{0, 300, 1280, 720})
                        .children(CHOICE_1, CHOICE_2, DEGENERATE, INVERTED).json(),
                new N(CHOICE_1).role("button").label("去食堂").actions("click")
                        .bounds(new int[]{200, 320, 600, 380}).json(),
                new N(CHOICE_2).role("button").label("去图书馆").actions("click")
                        .bounds(new int[]{200, 400, 600, 460}).json(),
                // 零宽与反序边界：一律不参与命中。
                new N(DEGENERATE).role("button").label("零宽").actions("click")
                        .bounds(new int[]{10, 310, 10, 320}).json(),
                new N(INVERTED).role("button").label("反序").actions("click")
                        .bounds(new int[]{20, 320, 10, 310}).json(),
                // 不可达：树里没有它的入口，读屏不该看见它。
                new N(ORPHAN).role("button").label("孤儿").actions("click")
                        .bounds(new int[]{400, 350, 500, 370}).json(),
                // 自环：遍历必须带访问集合，否则直接栈溢出。
                new N(SELF_LOOP).role("group").label("自环").children(SELF_LOOP).json());
    }

    private static Snapshot.Node node(Snapshot snapshot, long nodeId) {
        Snapshot.Node node = snapshot.nodeForVirtualId(snapshot.virtualIdForNodeId(nodeId));
        expect(node != null, "节点必须在树里：" + nodeId);
        return node;
    }

    public static void main(String[] args) {
        activationPolicy();
        jsonParser();
        snapshotMapping();
        hitTesting();
        actionRouting();
        livePolicy();
        speechLocales();
        boundsFallback();
        readableFocus();
        clearedTree();
        System.out.println("Android accessibility host checks passed.");
    }

    private static void activationPolicy() {
        // 只看 isEnabled() 的实现会在这里误触发：密码管理器、跳广告插件与自动化工具
        // 都会让 isEnabled() 为真，但既没有触摸浏览也没有语音反馈服务。
        expect(!ActivationPolicy.shouldActivate(false, false),
                "既没有触摸浏览也没有语音反馈服务时绝不能激活");
        expect(ActivationPolicy.shouldActivate(true, false), "触摸浏览必须激活");
        expect(ActivationPolicy.shouldActivate(false, true), "语音反馈服务必须激活");
        expect(ActivationPolicy.shouldActivate(true, true), "两者都有必须激活");

        expect(!ActivationPolicy.shouldActivate(false, (List<?>) null), "服务列表为 null 不能激活");
        expect(!ActivationPolicy.shouldActivate(false, Collections.emptyList()),
                "空的语音反馈服务列表不能激活");
        expect(ActivationPolicy.shouldActivate(false, Arrays.asList("talkback")),
                "非空的语音反馈服务列表必须激活");
        expect(ActivationPolicy.shouldActivate(true, Collections.emptyList()),
                "触摸浏览本身就够了，不依赖服务列表");
    }

    private static void jsonParser() {
        Object parsed = Json.parse("{\"a\":[1,2.5,true,false,null,\"x\"],\"b\":{}}");
        expect(parsed instanceof java.util.Map, "顶层必须是对象");
        Object list = ((java.util.Map<?, ?>) parsed).get("a");
        expect(list instanceof List, "数组必须解析成 List");
        List<?> items = (List<?>) list;
        expectEquals(((Long) items.get(0)).longValue(), 1L, "整数必须保持 long");
        expect(((Double) items.get(1)).doubleValue() == 2.5d, "小数必须解析成 double");
        expect(Boolean.TRUE.equals(items.get(2)) && Boolean.FALSE.equals(items.get(3)), "布尔必须解析");
        expect(items.get(4) == null, "null 必须解析成 null");
        expect("x".equals(items.get(5)), "字符串必须解析");

        String escaped = (String) Json.parse("\"\\\"\\\\\\/\\b\\f\\n\\r\\t\\u4e2d\"");
        expect("\"\\/\b\f\n\r\t中".equals(escaped), "转义序列必须逐个还原：" + escaped);

        String[] broken = {"", "{", "{\"a\":}", "{\"a\":1}x", "[1,]", "nul", "\"未闭合"};
        for (String text : broken) {
            boolean threw = false;
            try {
                Json.parse(text);
            } catch (IllegalArgumentException expected) {
                threw = true;
            }
            expect(threw, "坏 JSON 必须抛异常而不是猜：" + text);
        }

        expectEquals(Json.id("12").longValue(), 12L, "十进制字符串必须解析");
        expect(Json.id("abc") == null, "非数字 id 必须拒绝");
        expect(Json.id("") == null, "空 id 必须拒绝");
        expect(Json.id("-1") == null, "负号 id 必须拒绝");
        expect(Json.id(Long.valueOf(12L)) == null, "JSON 数字 id 必须拒绝：精度会丢");
        expectEquals(Json.id("18446744073709551615").longValue(), -1L,
                "超出有符号范围时必须保留完整位模式");
    }

    private static void snapshotMapping() {
        VirtualIds ids = new VirtualIds();
        Snapshot first = Snapshot.parse(readingFrame(), ids);
        expect(!first.empty, "合法快照必须解析成功");
        expectEquals(first.rootVirtualId(), VirtualIds.ROOT, "根节点固定为 ROOT");
        expectEquals(first.virtualIdForNodeId(ROOT), VirtualIds.ROOT, "根节点 id 映射");
        expectEquals(first.focusVirtualId(), first.virtualIdForNodeId(ITEM_A), "焦点必须映射到被聚焦的节点");

        // 低 32 位相同的两个节点必须映射到互不相同的虚拟 id。
        expectEquals((int) ITEM_A, (int) ITEM_B, "测试前提：两个节点的低 32 位必须相同");
        expectEquals(ITEM_B - ITEM_A, 0x0100000000L, "测试前提：两个节点只差第 32 位");
        int virtualA = first.virtualIdForNodeId(ITEM_A);
        int virtualB = first.virtualIdForNodeId(ITEM_B);
        expect(virtualA != Snapshot.INVALID && virtualB != Snapshot.INVALID, "两个节点都必须有虚拟 id");
        expect(virtualA != virtualB, "低 32 位相同的节点必须映射到不同虚拟 id");
        expect(virtualA != VirtualIds.ROOT && virtualB != VirtualIds.ROOT, "非根节点不许占用 ROOT");

        Snapshot.Node itemA = node(first, ITEM_A);
        expectEquals(itemA.id, ITEM_A, "节点身份必须原样还原");
        expectEquals(itemA.pos.intValue(), 24L, "全局位置必须保留");
        expectEquals(itemA.size.intValue(), 7010L, "全局总数必须保留");
        expectEquals(itemA.bounds[0], 100L, "物理像素必须原样保留");
        expectEquals(itemA.bounds[3], 160L, "物理像素必须原样保留");
        expectEquals(itemA.customIds.length, 3L, "条目级自定义动作必须保留");
        expectEquals(itemA.customIds[0], 10L, "自定义动作 id 必须保留");
        expect("重听这一句的配音".equals(itemA.customLabels[0]), "自定义动作名称必须保留");
        expect(!first.modal, "阅读页不是模态层");

        // 容器必须报全局总数，而不是窗口内条数。
        Snapshot.Node group = node(first, GROUP);
        expectEquals(group.collectionSize, 7010L, "列表必须报全局总数");
        expectEquals(group.childVirtualIds.length, 4L, "列表必须连上窗口内的全部条目与翻窗节点");

        // 64 位身份不许走 JSON 数字。
        expect((long) Double.parseDouble(Long.toString(HUGE)) != HUGE, "测试前提：HUGE 必须超出 double 精度");
        Snapshot huge = Snapshot.parse(frame(ROOT, null, false, 1, "阅读",
                new N(ROOT).role("window").label("阅读").children(HUGE).json(),
                new N(HUGE).role("list_item").label("巨号").actions("click").json()), ids);
        expectEquals(node(huge, HUGE).id, HUGE, "64 位节点 id 不许丢精度");

        // 连续两帧同节点必须复用同一个虚拟 id，否则 TalkBack 焦点会跳飞。
        int before = first.virtualIdForNodeId(ITEM_A);
        Snapshot second = Snapshot.parse(readingFrame("第 25 项（改）"), ids);
        expectEquals(second.virtualIdForNodeId(ITEM_A), before, "跨帧同节点必须复用虚拟 id");
        expect("第 25 项（改）".equals(node(second, ITEM_A).label), "新快照必须真的更新内容");

        // 缺席一帧仍复用；长期缺席后回收，虚拟 id 永不复用。
        String withoutA = frame(ROOT, null, false, 1, "阅读",
                new N(ROOT).role("window").label("阅读").children(LINE).json(),
                new N(LINE).role("label").value("早上好。").json());
        Snapshot absent = Snapshot.parse(withoutA, ids);
        expectEquals(absent.virtualIdForNodeId(ITEM_A), Snapshot.INVALID, "不在树里的节点不该有虚拟 id");
        Snapshot back = Snapshot.parse(readingFrame(), ids);
        expectEquals(back.virtualIdForNodeId(ITEM_A), before, "缺席一帧后回来仍必须复用");
        for (int i = 0; i < 12; i++) Snapshot.parse(withoutA, ids);
        Snapshot recycled = Snapshot.parse(readingFrame(), ids);
        expect(recycled.virtualIdForNodeId(ITEM_A) != before, "长期缺席后必须重新分配，绝不复用旧 id");

        // 坏载荷一律退回空快照：宁可停在上一个可用的树上，也不能把游戏搞崩。
        String[] broken = {
                "{}",
                "{\"nodes\":[]}",
                "{\"root\":\"1\",\"nodes\":\"x\"}",
                "{\"root\":\"1\",\"nodes\":[]}",
                "not json",
                "{\"root\":\"1\",\"nodes\":[{\"role\":\"button\"}]}",
        };
        for (String text : broken) {
            Snapshot empty = Snapshot.parse(text, ids);
            expect(empty.empty, "坏载荷必须退回空快照：" + text);
            expectEquals(empty.rootVirtualId(), Snapshot.INVALID, "空快照没有根");
            expectEquals(empty.focusVirtualId(), Snapshot.INVALID, "空快照没有焦点");
        }

        // 模态层与不可达 / 自环节点。
        Snapshot modal = Snapshot.parse(hitFrame(), ids);
        expect(modal.modal, "模态层标志必须保留");
        expect(node(modal, OVERLAY).modal, "节点级模态标志必须保留");
        expectEquals(modal.virtualIdForNodeId(ORPHAN), Snapshot.INVALID, "不可达节点不许暴露给读屏");
        // 自环：节点本身可达一次，但它指向自己的那条边绝不能再挂一遍。
        Snapshot.Node loop = node(modal, SELF_LOOP);
        expectEquals(loop.childVirtualIds.length, 0L, "自环不得把节点挂成自己的孩子");
        expectEquals(modal.focusVirtualId(), modal.virtualIdForNodeId(CHOICE_1), "模态层焦点必须映射");
    }

    private static void hitTesting() {
        Snapshot snapshot = Snapshot.parse(hitFrame(), new VirtualIds());
        int choice1 = snapshot.virtualIdForNodeId(CHOICE_1);
        int choice2 = snapshot.virtualIdForNodeId(CHOICE_2);
        int overlay = snapshot.virtualIdForNodeId(OVERLAY);

        // 整屏浮层绝不能把底下的分支按钮吞掉。
        expectEquals(HitTester.hit(snapshot, 400, 350), choice1, "必须命中最深的可交互叶子");
        expectEquals(HitTester.hit(snapshot, 400, 430), choice2, "第二个分支按钮");
        expectEquals(HitTester.hit(snapshot, 200, 320), choice1, "边界包含左上角");
        expectEquals(HitTester.hit(snapshot, 199, 350), overlay, "只有浮层覆盖时才落到父容器");

        // 空白与越界。
        expectEquals(HitTester.hit(snapshot, 50, 100), View.NO_ID, "空白区域必须返回 NO_ID");
        expectEquals(HitTester.hit(snapshot, -10, 350), View.NO_ID, "负坐标必须返回 NO_ID");
        expectEquals(HitTester.hit(snapshot, 5000, 5000), View.NO_ID, "越界坐标必须返回 NO_ID");
        // 零宽与反序边界：面积非正的节点永远不该被命中，全屏扫描一遍。
        int degenerate = snapshot.virtualIdForNodeId(DEGENERATE);
        int inverted = snapshot.virtualIdForNodeId(INVERTED);
        for (int y = 0; y <= 720; y += 6) {
            for (int x = 0; x <= 1280; x += 6) {
                int hit = HitTester.hit(snapshot, x, y);
                expect(hit != degenerate && hit != inverted, "退化边界永远不该被命中：" + x + "," + y);
            }
        }
        expectEquals(HitTester.hit(Snapshot.empty(), 0, 0), View.NO_ID, "空快照必须返回 NO_ID");
        expectEquals(HitTester.hit(null, 0, 0), View.NO_ID, "null 快照必须返回 NO_ID");

        // 没有 bounds 的节点（容器）不参与命中。
        expectEquals(HitTester.hit(snapshot, 640, 700), overlay, "浮层内部空白仍归浮层");
    }

    private static void actionRouting() {
        Snapshot snapshot = Snapshot.parse(readingFrame(), new VirtualIds());
        Snapshot.Node itemA = node(snapshot, ITEM_A);
        Snapshot.Node nextPage = node(snapshot, NEXT_PAGE);
        Snapshot.Node prevPage = node(snapshot, PREV_PAGE);
        Snapshot.Node line = node(snapshot, LINE);

        // 点击。
        int[] click = ActionRouter.route(itemA, AccessibilityNodeInfo.ACTION_CLICK);
        expect(click != null, "条目必须接受点击");
        expectEquals(click[0], ActionRouter.CLICK, "点击必须映射成 CLICK");
        expectEquals(click[1], ActionRouter.NO_CUSTOM_ACTION, "标准动作不带自定义 id");
        expect(ActionRouter.route(line, AccessibilityNodeInfo.ACTION_CLICK) == null,
                "没有声明任何动作的正文节点不许回传");
        expect(ActionRouter.route(itemA, AccessibilityNodeInfo.ACTION_LONG_CLICK) == null,
                "未声明的动作一律拒绝，不猜");

        // 翻窗。
        int[] forward = ActionRouter.route(nextPage, AccessibilityNodeInfo.ACTION_SCROLL_FORWARD);
        expect(forward != null && forward[0] == ActionRouter.SCROLL_DOWN, "下一窗必须映射成 SCROLL_DOWN");
        int[] backward = ActionRouter.route(prevPage, AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD);
        expect(backward != null && backward[0] == ActionRouter.SCROLL_UP, "上一窗必须映射成 SCROLL_UP");
        expect(ActionRouter.route(nextPage, AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD) == null,
                "只声明向后翻的节点不接受向前翻");
        // 读屏双击「下一窗」必须真的翻页，而不是毫无反应。
        int[] doubleTap = ActionRouter.route(nextPage, AccessibilityNodeInfo.ACTION_CLICK);
        expect(doubleTap != null && doubleTap[0] == ActionRouter.SCROLL_DOWN,
                "双击只声明滚动的按钮必须落到它唯一声明的动作上");

        // 自定义动作：1..=12 全部路由回原 id，且不许撞上框架常量。
        for (int customId = ActionRouter.CUSTOM_MIN; customId <= ActionRouter.CUSTOM_MAX; customId++) {
            int namespaced = ActionRouter.customActionId(customId);
            expect(ActionRouter.isCustomAction(namespaced), "命名空间内的动作必须被识别：" + customId);
            expect(namespaced != AccessibilityNodeInfo.ACTION_FOCUS
                    && namespaced != AccessibilityNodeInfo.ACTION_CLEAR_FOCUS
                    && namespaced != AccessibilityNodeInfo.ACTION_SELECT
                    && namespaced != AccessibilityNodeInfo.ACTION_CLEAR_SELECTION
                    && namespaced != AccessibilityNodeInfo.ACTION_CLICK,
                    "自定义动作不许撞上框架标准动作：" + customId);
            expect(!ActionRouter.isCustomAction(AccessibilityNodeInfo.ACTION_CLICK),
                    "框架标准动作不许被当成自定义动作");
            expectEquals(ActionRouter.customIdOf(namespaced), customId, "自定义 id 必须原样还原");
        }
        expect(!ActionRouter.isCustomAction(ActionRouter.customActionId(13)), "13 不在协议范围内");
        int[] replay = ActionRouter.route(itemA, ActionRouter.customActionId(10));
        expect(replay != null && replay[0] == ActionRouter.CLICK && replay[1] == 10,
                "条目级「重听这一句的配音」必须路由回 10");
        int[] keep = ActionRouter.route(itemA, ActionRouter.customActionId(12));
        expect(keep != null && keep[1] == 12, "条目级「收藏这一句」必须路由回 12");
        expect(ActionRouter.route(itemA, ActionRouter.customActionId(1)) == null,
                "节点没声明的动作不许回传");
        expect(ActionRouter.route(nextPage, ActionRouter.customActionId(10)) == null,
                "翻窗节点没有条目级动作");

        // 禁用与空节点。
        Snapshot disabled = Snapshot.parse(frame(ROOT, null, false, 1, "阅读",
                new N(ROOT).role("window").label("阅读").children(LINE).json(),
                new N(LINE).role("button").label("禁用").disabled(true).actions("click").json()),
                new VirtualIds());
        expect(ActionRouter.route(node(disabled, LINE), AccessibilityNodeInfo.ACTION_CLICK) == null,
                "禁用节点不许回传动作");
        expect(ActionRouter.route(null, AccessibilityNodeInfo.ACTION_CLICK) == null, "空节点必须拒绝");

        // 滑块：只接受增减；点击没有意义。
        Snapshot slider = Snapshot.parse(frame(ROOT, null, false, 1, "阅读",
                new N(ROOT).role("window").label("阅读").children(LINE).json(),
                new N(LINE).role("slider").label("语速").value("50%")
                        .actions("inc", "dec").json()), new VirtualIds());
        Snapshot.Node rate = node(slider, LINE);
        int[] up = ActionRouter.route(rate, AccessibilityNodeInfo.ACTION_SCROLL_FORWARD);
        expect(up != null && up[0] == ActionRouter.INCREMENT, "滑块向前必须映射成 INCREMENT");
        int[] down = ActionRouter.route(rate, AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD);
        expect(down != null && down[0] == ActionRouter.DECREMENT, "滑块向后必须映射成 DECREMENT");
        expect(ActionRouter.route(rate, AccessibilityNodeInfo.ACTION_CLICK) == null,
                "滑块同时声明增减：双击它没有意义，不许猜");

        // 绝对定位只能折算成一次增减，方向判不出来就拒绝。
        int[] raise = ActionRouter.routeProgress(rate, 80f);
        expect(raise != null && raise[0] == ActionRouter.INCREMENT, "目标更大必须是 INCREMENT");
        int[] lower = ActionRouter.routeProgress(rate, 20f);
        expect(lower != null && lower[0] == ActionRouter.DECREMENT, "目标更小必须是 DECREMENT");
        expect(ActionRouter.routeProgress(rate, 50f) == null, "目标相同不必回传");
        expect(ActionRouter.routeProgress(itemA, 80f) == null, "没有增减动作的节点不接受绝对定位");
        Snapshot textValue = Snapshot.parse(frame(ROOT, null, false, 1, "阅读",
                new N(ROOT).role("window").label("阅读").children(LINE).json(),
                new N(LINE).role("slider").label("语速").value("1.5 倍")
                        .actions("inc", "dec").json()), new VirtualIds());
        expect(ActionRouter.routeProgress(node(textValue, LINE), 2f) == null,
                "单位对不上时绝不猜方向");

        expect(ActionRouter.leadingNumber("50%").floatValue() == 50f, "百分数必须能读");
        expect(ActionRouter.leadingNumber("1.5").floatValue() == 1.5f, "小数必须能读");
        expect(ActionRouter.leadingNumber("1.5x") == null, "带单位后缀必须拒绝");
        expect(ActionRouter.leadingNumber("") == null, "空值必须拒绝");
        expect(ActionRouter.leadingNumber("开启") == null, "非数字必须拒绝");
        expect(ActionRouter.leadingNumber(null) == null, "null 必须拒绝");
    }

    private static void livePolicy() {
        Snapshot snapshot = Snapshot.parse(readingFrame(), new VirtualIds());
        expectEquals(LivePolicy.liveRegion(node(snapshot, ANNOUNCER)),
                View.ACCESSIBILITY_LIVE_REGION_NONE,
                "门控播报器不许再挂 LiveRegion：会和 announceForAccessibility 念两遍");
        expectEquals(LivePolicy.liveRegion(node(snapshot, ITEM_A)),
                View.ACCESSIBILITY_LIVE_REGION_NONE, "条目不许挂 LiveRegion");
        expectEquals(LivePolicy.liveRegion(null), View.ACCESSIBILITY_LIVE_REGION_NONE, "空节点同样不挂");

        // 合成文本：TalkBack 的 contentDescription 会盖掉 text，所以必须合成一段。
        Snapshot.Node itemA = node(snapshot, ITEM_A);
        expect("第 25 项，去食堂".equals(itemA.spoken()), "标题与取值必须合成一句：" + itemA.spoken());
        Snapshot.Node line = node(snapshot, LINE);
        expect("早上好。".equals(line.spoken()), "正文只有取值时直接念取值");
        Snapshot.Node group = node(snapshot, GROUP);
        expect(group.isContainer(), "列表是容器");
        expect("时间线".equals(group.spoken()), "容器名称原样保留");
    }

    private static void speechLocales() {
        expect(AccessibilitySpeech.localeOf("zh-Hans").equals(java.util.Locale.SIMPLIFIED_CHINESE),
                "中文必须落到简体中文，否则会串音");
        expect(AccessibilitySpeech.localeOf("ja").equals(java.util.Locale.JAPANESE),
                "日文必须落到日语，否则会用中文音读日文");
        expect(AccessibilitySpeech.localeOf("JA-JP").equals(java.util.Locale.JAPANESE),
                "语言标签大小写不敏感");
    }

    private static void boundsFallback() {
        int[] out = new int[4];
        // 缺 bounds 必须回退到宿主矩形：TalkBack 会把空矩形当成屏幕外节点整个跳过，
        // 而剧情正文、无障碍面板的全部 9 行、所有分支选项/历史/时间线条目与翻窗按钮
        // 在 Rust 侧都是 bounds: null，不回退就一个都划不到。
        expect(!Snapshot.Node.resolveBounds(null, 40, 24, 1320, 744, out),
                "没有 bounds 必须回退到宿主矩形");
        expectEquals(out[0], 40, "回退矩形左边界");
        expectEquals(out[1], 24, "回退矩形上边界");
        expectEquals(out[2], 1320, "回退矩形右边界");
        expectEquals(out[3], 744, "回退矩形下边界");

        // 宿主还没量出尺寸：宽高也必须至少 1px，绝不能交出空矩形。
        expect(!Snapshot.Node.resolveBounds(null, 10, 10, 10, 10, out), "退化宿主同样回退");
        expectEquals(out[2], 11, "回退矩形宽度至少 1px");
        expectEquals(out[3], 11, "回退矩形高度至少 1px");

        // 零宽、零高与反序边界一律视为退化。
        expect(!Snapshot.Node.resolveBounds(new int[]{10, 310, 10, 320}, 0, 0, 1280, 720, out),
                "零宽边界必须回退");
        expect(!Snapshot.Node.resolveBounds(new int[]{10, 310, 20, 310}, 0, 0, 1280, 720, out),
                "零高边界必须回退");
        expect(!Snapshot.Node.resolveBounds(new int[]{20, 320, 10, 310}, 0, 0, 1280, 720, out),
                "反序边界必须回退");

        // 正常边界：原样加上宿主屏幕原点。
        expect(Snapshot.Node.resolveBounds(new int[]{100, 100, 1280, 160}, 40, 24, 1320, 744, out),
                "有效边界必须保留");
        expectEquals(out[0], 140, "有效边界左");
        expectEquals(out[1], 124, "有效边界上");
        expectEquals(out[2], 1320, "有效边界右");
        expectEquals(out[3], 184, "有效边界下");

        // 回退只影响 nodeInfo：HitTester 仍然只认原始 bounds，触摸探索命中不变。
        Snapshot snapshot = Snapshot.parse(hitFrame(), new VirtualIds());
        expectEquals(HitTester.hit(snapshot, 5, 5), View.NO_ID,
                "回退矩形不许把整屏算成某个节点的命中区");
    }

    private static void readableFocus() {
        Snapshot snapshot = Snapshot.parse(readingFrame(), new VirtualIds());
        Snapshot.Node line = node(snapshot, LINE);
        // 剧情正文没有任何动作：只按「有动作才可聚焦」处理的话 TalkBack 会整段跳过，
        // 玩家连一句台词都划不到。
        expect(!line.interactive(), "测试前提：正文没有动作");
        expect(line.isReadableFocusable(), "非容器且念得出内容的正文必须可聚焦");
        expect(node(snapshot, ANNOUNCER).isReadableFocusable(), "播报器必须可聚焦");

        Snapshot.Node group = node(snapshot, GROUP);
        expect(group.isContainer(), "列表是容器");
        expect(!group.isReadableFocusable(), "容器不许抢走孩子的焦点");

        // 什么都念不出来的节点不该占一个焦点位。
        Snapshot bare = Snapshot.parse(
                frame(ROOT, null, false, 1, "阅读",
                        new N(ROOT).role("window").label("阅读").children(LINE).json(),
                        new N(LINE).role("label").json()),
                new VirtualIds());
        expect(!node(bare, LINE).isReadableFocusable(), "念不出内容的节点不许可聚焦");
    }

    private static void clearedTree() {
        // clearAccessibilityTree 之后 Java 侧必须回到空快照：根与焦点都不许残留，
        // 否则 TalkBack 会停在一棵已经作废的面板树上，焦点还在、点哪都不动。
        Snapshot empty = Snapshot.empty();
        expect(empty.empty, "空快照必须自报为空");
        expectEquals(empty.rootVirtualId(), Snapshot.INVALID, "清树后不许残留根节点");
        expectEquals(empty.focusVirtualId(), Snapshot.INVALID, "清树后不许残留焦点");
        expectEquals(empty.virtualIdForNodeId(ROOT), Snapshot.INVALID, "清树后不许残留任何节点");
        expect(empty.nodes().isEmpty(), "清树后节点表必须为空");
        expectEquals(HitTester.hit(empty, 100, 100), View.NO_ID, "空树不许命中任何节点");
    }
}
