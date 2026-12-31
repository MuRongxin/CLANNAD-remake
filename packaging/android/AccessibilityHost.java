package org.springhill.clannadremake;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.graphics.Rect;
import android.os.Build;
import android.os.Bundle;
import android.text.SpannableString;
import android.text.style.LocaleSpan;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewParent;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityNodeProvider;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * Android 原生无障碍宿主：把 Rust 推来的整页语义快照变成 TalkBack 能读的虚拟节点树，
 * 再把读屏的动作原路回传给 Rust。
 *
 * <p><b>休眠态零代价。</b>读屏没开时宿主视图保持 {@link View#GONE}：不解析 JSON、不构造
 * 节点、不发任何无障碍事件、不碰 JNI。激活判定只有 {@link ActivationPolicy} 两个条件
 * （触摸浏览或语音反馈服务），<b>绝不</b>只看 {@code AccessibilityManager.isEnabled()}——
 * 密码管理器、跳广告插件与自动化工具都会让 {@code isEnabled()} 为真。
 *
 * <p><b>纯 Java 内核。</b>{@link ActivationPolicy}、{@link Json}、{@link VirtualIds}、
 * {@link Snapshot}、{@link HitTester}、{@link ActionRouter}、{@link LivePolicy}
 * 不碰任何 Android 运行时对象，宿主机 JVM 可以直接跑完，
 * 见 {@code packaging/android/tests/AccessibilityTest.java}。
 * 之所以自带 JSON 解析器而不复用 {@code org.json}：{@code android.jar} 里的
 * {@code org.json} 全是 {@code Stub!}，宿主机单测一调用就抛。
 */
public final class AccessibilityHost extends View {
    /** 宿主视图自身在 {@link AccessibilityNodeProvider} 里的 id。 */
    static final int HOST_VIEW_ID = View.NO_ID;
    private static final int[] EMPTY_INTS = new int[0];
    private static final long[] EMPTY_LONGS = new long[0];
    private static final String[] EMPTY_STRINGS = new String[0];

    // ───────────────────────── 纯 Java 可测内核 ─────────────────────────

    /** 读屏激活判定：只有触摸浏览或语音反馈服务才算，{@code isEnabled()} 不算。 */
    static final class ActivationPolicy {
        private ActivationPolicy() {}

        static boolean shouldActivate(boolean touchExplorationEnabled, boolean hasSpokenFeedbackService) {
            return touchExplorationEnabled || hasSpokenFeedbackService;
        }

        /** 壳层把 {@code getEnabledAccessibilityServiceList(FEEDBACK_SPOKEN)} 的结果直接传进来。 */
        static boolean shouldActivate(boolean touchExplorationEnabled, List<?> spokenServices) {
            return shouldActivate(touchExplorationEnabled, spokenServices != null && !spokenServices.isEmpty());
        }
    }

    /** 零依赖 JSON 解析器：只解析 Rust 快照用得到的形状，语法错误一律抛。 */
    static final class Json {
        private final String text;
        private int at;

        private Json(String text) {
            this.text = text;
        }

        /** 解析一个完整 JSON 值；尾部还有内容或语法错误一律抛 {@link IllegalArgumentException}。 */
        static Object parse(String text) {
            if (text == null) throw new IllegalArgumentException("null json");
            Json json = new Json(text);
            json.skipSpace();
            Object value = json.value();
            json.skipSpace();
            if (json.at != text.length()) throw new IllegalArgumentException("trailing json");
            return value;
        }

        /**
         * 十进制字符串 → 64 位节点 id。JSON 数字会被读成 double，64 位身份一丢精度就废了，
         * 所以 Rust 一律发字符串；这里保留完整位模式（超出有符号范围时走无符号解析）。
         *
         * @return 解析不出来的 id 返回 {@code null}，绝不用哨兵值混过去。
         */
        static Long id(Object value) {
            if (!(value instanceof String)) return null;
            String digits = ((String) value).trim();
            if (digits.isEmpty() || digits.length() > 20) return null;
            for (int i = 0; i < digits.length(); i++) {
                char c = digits.charAt(i);
                if (c < '0' || c > '9') return null;
            }
            try {
                return Long.valueOf(Long.parseLong(digits));
            } catch (NumberFormatException overflow) {
                try {
                    return Long.valueOf(Long.parseUnsignedLong(digits));
                } catch (NumberFormatException unreadable) {
                    return null;
                }
            }
        }

        private void skipSpace() {
            while (at < text.length()) {
                char c = text.charAt(at);
                if (c != ' ' && c != '\t' && c != '\n' && c != '\r') return;
                at++;
            }
        }

        private boolean peek(char c) {
            return at < text.length() && text.charAt(at) == c;
        }

        private void expect(String word) {
            if (!text.startsWith(word, at)) throw new IllegalArgumentException("expected " + word);
            at += word.length();
        }

        private Object value() {
            if (at >= text.length()) throw new IllegalArgumentException("unexpected end");
            char c = text.charAt(at);
            switch (c) {
                case '{':
                    return object();
                case '[':
                    return array();
                case '"':
                    return string();
                case 't':
                    expect("true");
                    return Boolean.TRUE;
                case 'f':
                    expect("false");
                    return Boolean.FALSE;
                case 'n':
                    expect("null");
                    return null;
                default:
                    return number();
            }
        }

        private Map<String, Object> object() {
            at++;
            Map<String, Object> out = new LinkedHashMap<>();
            skipSpace();
            if (peek('}')) {
                at++;
                return out;
            }
            while (true) {
                skipSpace();
                String key = string();
                skipSpace();
                if (!peek(':')) throw new IllegalArgumentException("expected ':'");
                at++;
                skipSpace();
                out.put(key, value());
                skipSpace();
                if (peek(',')) {
                    at++;
                    continue;
                }
                if (peek('}')) {
                    at++;
                    return out;
                }
                throw new IllegalArgumentException("expected ',' or '}'");
            }
        }

        private List<Object> array() {
            at++;
            List<Object> out = new ArrayList<>();
            skipSpace();
            if (peek(']')) {
                at++;
                return out;
            }
            while (true) {
                skipSpace();
                out.add(value());
                skipSpace();
                if (peek(',')) {
                    at++;
                    continue;
                }
                if (peek(']')) {
                    at++;
                    return out;
                }
                throw new IllegalArgumentException("expected ',' or ']'");
            }
        }

        private String string() {
            if (!peek('"')) throw new IllegalArgumentException("expected string");
            at++;
            StringBuilder out = new StringBuilder();
            while (true) {
                if (at >= text.length()) throw new IllegalArgumentException("unterminated string");
                char c = text.charAt(at++);
                if (c == '"') return out.toString();
                if (c != '\\') {
                    out.append(c);
                    continue;
                }
                if (at >= text.length()) throw new IllegalArgumentException("bad escape");
                char escape = text.charAt(at++);
                switch (escape) {
                    case '"':
                        out.append('"');
                        break;
                    case '\\':
                        out.append('\\');
                        break;
                    case '/':
                        out.append('/');
                        break;
                    case 'b':
                        out.append('\b');
                        break;
                    case 'f':
                        out.append('\f');
                        break;
                    case 'n':
                        out.append('\n');
                        break;
                    case 'r':
                        out.append('\r');
                        break;
                    case 't':
                        out.append('\t');
                        break;
                    case 'u':
                        if (at + 4 > text.length()) throw new IllegalArgumentException("bad unicode escape");
                        out.append((char) Integer.parseInt(text.substring(at, at + 4), 16));
                        at += 4;
                        break;
                    default:
                        throw new IllegalArgumentException("bad escape");
                }
            }
        }

        private Object number() {
            int start = at;
            if (peek('-')) at++;
            while (at < text.length() && isDigit(text.charAt(at))) at++;
            boolean integral = true;
            if (at < text.length() && text.charAt(at) == '.') {
                integral = false;
                at++;
                while (at < text.length() && isDigit(text.charAt(at))) at++;
            }
            if (at < text.length() && (text.charAt(at) == 'e' || text.charAt(at) == 'E')) {
                integral = false;
                at++;
                if (at < text.length() && (text.charAt(at) == '+' || text.charAt(at) == '-')) at++;
                while (at < text.length() && isDigit(text.charAt(at))) at++;
            }
            if (start == at) throw new IllegalArgumentException("expected number");
            String token = text.substring(start, at);
            if (integral) {
                try {
                    return Long.valueOf(Long.parseLong(token));
                } catch (NumberFormatException overflow) {
                    return Double.valueOf(Double.parseDouble(token));
                }
            }
            return Double.valueOf(Double.parseDouble(token));
        }

        private static boolean isDigit(char c) {
            return c >= '0' && c <= '9';
        }
    }

    /**
     * {@code long} 节点 id ↔ {@code int} 虚拟 id 的稳定映射。
     *
     * <p>64 位身份<b>绝不能</b>直接 {@code (int) id} 截断：低 32 位相同的两个节点会撞成
     * 同一个虚拟 id，读屏会把两个不同控件当成一个。映射表跨帧保留，同一个节点 id 永远
     * 拿到同一个虚拟 id，否则 TalkBack 的焦点会在每次刷新时跳飞。
     *
     * <p>根节点固定占用 {@link #ROOT}：窗口根不该因为页面切换而换身份。
     */
    static final class VirtualIds {
        static final int ROOT = 1;
        /** 一个节点 id 缺席超过这么多帧就回收：虚拟 id 只增不减，永不复用。 */
        private static final long KEEP_FRAMES = 8;

        private final LinkedHashMap<Long, Integer> forward = new LinkedHashMap<>();
        private final HashMap<Long, Long> seen = new HashMap<>();
        private long frame;
        private int next = ROOT + 1;

        void beginFrame() {
            frame++;
        }

        int acquire(long nodeId, boolean root) {
            if (root) return ROOT;
            Integer known = forward.get(nodeId);
            if (known != null) {
                seen.put(nodeId, Long.valueOf(frame));
                return known.intValue();
            }
            if (next == Integer.MAX_VALUE) {
                // 用尽时清空重编号：绝不能回绕成负数撞上 View.NO_ID。
                forward.clear();
                seen.clear();
                next = ROOT + 1;
            }
            int id = next++;
            forward.put(nodeId, Integer.valueOf(id));
            seen.put(nodeId, Long.valueOf(frame));
            return id;
        }

        void evict() {
            long oldest = frame - KEEP_FRAMES;
            java.util.Iterator<Map.Entry<Long, Integer>> iterator = forward.entrySet().iterator();
            while (iterator.hasNext()) {
                Long key = iterator.next().getKey();
                Long last = seen.get(key);
                if (last == null || last.longValue() < oldest) {
                    iterator.remove();
                    seen.remove(key);
                }
            }
        }

        int size() {
            return forward.size();
        }
    }

    /** 一帧整页快照：只暴露从根走得到的节点，父子关系与集合信息在这里一次算完。 */
    static final class Snapshot {
        static final int INVALID = View.NO_ID;
        /** 单页节点上限。Rust 侧窗口虚拟化后每页 ≤96 个，这里只是防坏载荷的兜底。 */
        static final int MAX_NODES = 512;

        final boolean empty;
        final long rootId;
        final int view;
        final String title;
        final boolean modal;
        private final Long focusId;
        private final Map<Long, Node> byNodeId;
        private final Map<Integer, Node> byVirtualId;

        private Snapshot(boolean empty, long rootId, Long focusId, int view, String title, boolean modal,
                         Map<Long, Node> byNodeId, Map<Integer, Node> byVirtualId) {
            this.empty = empty;
            this.rootId = rootId;
            this.focusId = focusId;
            this.view = view;
            this.title = title;
            this.modal = modal;
            this.byNodeId = byNodeId;
            this.byVirtualId = byVirtualId;
        }

        static Snapshot empty() {
            return new Snapshot(true, 0L, null, 0, "", false,
                    Collections.<Long, Node>emptyMap(), Collections.<Integer, Node>emptyMap());
        }

        /**
         * 解析 Rust 下发的整页快照。**任何**结构性问题都退回空快照：
         * 宁可让读屏停在上一个可用的树上，也不能把游戏搞崩。
         */
        @SuppressWarnings("unchecked")
        static Snapshot parse(String json, VirtualIds ids) {
            Object parsed;
            try {
                parsed = Json.parse(json);
            } catch (RuntimeException broken) {
                return empty();
            }
            if (!(parsed instanceof Map)) return empty();
            Map<String, Object> top = (Map<String, Object>) parsed;
            Long rootId = Json.id(top.get("root"));
            Object rawNodes = top.get("nodes");
            if (rootId == null || !(rawNodes instanceof List)) return empty();

            Map<Long, Node> all = new LinkedHashMap<>();
            for (Object item : (List<Object>) rawNodes) {
                if (!(item instanceof Map)) continue;
                Node node = Node.parse((Map<String, Object>) item);
                if (node == null || all.containsKey(Long.valueOf(node.id))) continue;
                all.put(Long.valueOf(node.id), node);
            }
            Node root = all.get(rootId);
            if (root == null) return empty();

            // 深度优先：只暴露从根走得到的节点，顺手定深度与父节点。
            Map<Long, Node> kept = new LinkedHashMap<>();
            List<Node> order = new ArrayList<>();
            collect(root, null, all, kept, order, 0);
            if (order.isEmpty()) return empty();

            ids.beginFrame();
            Map<Integer, Node> byVirtualId = new LinkedHashMap<>();
            for (Node node : order) {
                node.virtualId = ids.acquire(node.id, node == root);
                node.parentVirtualId = node.parent == null ? INVALID : node.parent.virtualId;
                byVirtualId.put(Integer.valueOf(node.virtualId), node);
            }
            for (Node node : order) {
                List<Integer> children = new ArrayList<>();
                for (long childId : node.children) {
                    Node child = kept.get(Long.valueOf(childId));
                    // 只连真正从自己走到的孩子：环与重复引用不能把同一节点挂两次。
                    if (child != null && child.parent == node) children.add(Integer.valueOf(child.virtualId));
                }
                node.childVirtualIds = toInts(children);
            }
            // 集合行数必须是全局总数：读屏要报「共 N 项」，报窗口内条数会和条目自述打架。
            for (int i = order.size() - 1; i >= 0; i--) {
                Node node = order.get(i);
                int size = node.size == null ? 0 : node.size.intValue();
                for (int childVirtualId : node.childVirtualIds) {
                    Node child = byVirtualId.get(Integer.valueOf(childVirtualId));
                    if (child != null) size = Math.max(size, child.collectionSize);
                }
                node.collectionSize = size;
            }
            ids.evict();

            Long focusId = Json.id(top.get("focus"));
            return new Snapshot(false, rootId.longValue(), focusId,
                    intOr(top.get("view"), 0), text(top, "title"), bool(top, "modal", false),
                    kept, byVirtualId);
        }

        private static void collect(Node node, Node parent, Map<Long, Node> all,
                                    Map<Long, Node> kept, List<Node> order, int depth) {
            if (order.size() >= MAX_NODES) return;
            if (kept.put(Long.valueOf(node.id), node) != null) return;
            node.parent = parent;
            node.depth = depth;
            order.add(node);
            for (long childId : node.children) {
                Node child = all.get(Long.valueOf(childId));
                if (child == null) continue;
                collect(child, node, all, kept, order, depth + 1);
            }
        }

        Node nodeForVirtualId(int virtualId) {
            return byVirtualId.get(Integer.valueOf(virtualId));
        }

        int virtualIdForNodeId(long nodeId) {
            Node node = byNodeId.get(Long.valueOf(nodeId));
            return node == null ? INVALID : node.virtualId;
        }

        int[] childrenOf(int virtualId) {
            Node node = byVirtualId.get(Integer.valueOf(virtualId));
            return node == null ? EMPTY_INTS : node.childVirtualIds;
        }

        int parentOf(int virtualId) {
            Node node = byVirtualId.get(Integer.valueOf(virtualId));
            return node == null ? INVALID : node.parentVirtualId;
        }

        int rootVirtualId() {
            return empty ? INVALID : VirtualIds.ROOT;
        }

        int focusVirtualId() {
            if (focusId == null) return INVALID;
            return virtualIdForNodeId(focusId.longValue());
        }

        Collection<Node> nodes() {
            return byVirtualId.values();
        }

        private static int[] toInts(List<Integer> values) {
            int[] out = new int[values.size()];
            for (int i = 0; i < out.length; i++) out[i] = values.get(i).intValue();
            return out;
        }

        private static String text(Map<String, Object> map, String key) {
            Object value = map.get(key);
            return value instanceof String ? (String) value : "";
        }

        private static boolean bool(Map<String, Object> map, String key, boolean fallback) {
            Object value = map.get(key);
            return value instanceof Boolean ? ((Boolean) value).booleanValue() : fallback;
        }

        private static Boolean boolOrNull(Map<String, Object> map, String key) {
            Object value = map.get(key);
            return value instanceof Boolean ? (Boolean) value : null;
        }

        private static int intOr(Object value, int fallback) {
            Integer parsed = integer(value);
            return parsed == null ? fallback : parsed.intValue();
        }

        private static Integer intOrNull(Map<String, Object> map, String key) {
            return integer(map.get(key));
        }

        private static Integer integer(Object value) {
            long number;
            if (value instanceof Long) {
                number = ((Long) value).longValue();
            } else if (value instanceof Double) {
                double real = ((Double) value).doubleValue();
                if (Double.isNaN(real) || Double.isInfinite(real)) return null;
                number = (long) real;
            } else {
                return null;
            }
            if (number < Integer.MIN_VALUE || number > Integer.MAX_VALUE) return null;
            return Integer.valueOf((int) number);
        }

        /** 一个语义节点。字段与 {@code src/a11y/android.rs} 的 JSON 一一对应。 */
        static final class Node {
            long id;
            String role = "";
            String label = "";
            String value = "";
            String desc = "";
            String lang = "";
            String live = "off";
            boolean modal;
            boolean disabled;
            Boolean selected;
            Boolean toggled;
            Integer pos;
            Integer size;
            /** 窗口物理像素 {@code [x0, y0, x1, y1]}；没有边界的节点不参与命中。 */
            int[] bounds;
            long[] children = EMPTY_LONGS;
            String[] actions = EMPTY_STRINGS;
            int[] customIds = EMPTY_INTS;
            String[] customLabels = EMPTY_STRINGS;

            Node parent;
            int depth;
            int virtualId = INVALID;
            int parentVirtualId = INVALID;
            int[] childVirtualIds = EMPTY_INTS;
            int collectionSize;

            @SuppressWarnings("unchecked")
            static Node parse(Map<String, Object> map) {
                Long id = Json.id(map.get("id"));
                if (id == null) return null;
                Node node = new Node();
                node.id = id.longValue();
                node.role = text(map, "role");
                node.label = text(map, "label");
                node.value = text(map, "value");
                node.desc = text(map, "desc");
                node.lang = text(map, "lang");
                node.live = text(map, "live");
                node.modal = bool(map, "modal", false);
                node.disabled = bool(map, "disabled", false);
                node.selected = boolOrNull(map, "selected");
                node.toggled = boolOrNull(map, "toggled");
                node.pos = intOrNull(map, "pos");
                node.size = intOrNull(map, "size");
                node.bounds = bounds(map.get("bounds"));
                node.children = ids(map.get("children"));
                node.actions = strings(map.get("actions"));
                Object custom = map.get("custom");
                if (custom instanceof List) {
                    List<Object> items = (List<Object>) custom;
                    int[] customIds = new int[items.size()];
                    String[] customLabels = new String[items.size()];
                    int count = 0;
                    for (Object item : items) {
                        if (!(item instanceof Map)) continue;
                        Map<String, Object> entry = (Map<String, Object>) item;
                        Integer customId = intOrNull(entry, "id");
                        if (customId == null) continue;
                        customIds[count] = customId.intValue();
                        customLabels[count] = text(entry, "label");
                        count++;
                    }
                    node.customIds = count == customIds.length ? customIds : Arrays.copyOf(customIds, count);
                    node.customLabels = count == customLabels.length
                            ? customLabels : Arrays.copyOf(customLabels, count);
                }
                return node;
            }

            boolean hasAction(String name) {
                for (String action : actions) {
                    if (action.equals(name)) return true;
                }
                return false;
            }

            boolean hasCustom(int customId) {
                for (int candidate : customIds) {
                    if (candidate == customId) return true;
                }
                return false;
            }

            boolean interactive() {
                return actions.length > 0 || customIds.length > 0;
            }

            boolean isContainer() {
                return "window".equals(role) || "group".equals(role)
                        || "dialog".equals(role) || "list".equals(role);
            }

            /**
             * 非容器且念得出内容的节点必须能被读屏聚焦。
             *
             * <p>剧情正文、播报器与纯文本条目没有任何动作，{@link #interactive()} 为假；
             * 只按「有动作才可聚焦」处理的话，TalkBack 会把整段正文当成不可聚焦的装饰
             * 直接跳过，玩家连一句台词都划不到。
             */
            boolean isReadableFocusable() {
                return !isContainer() && !spoken().isEmpty();
            }

            /**
             * 节点在屏幕上的矩形；缺边界或边界退化时回退到宿主矩形。
             *
             * <p>TalkBack 会把空矩形当成屏幕外节点整个跳过，而剧情正文、无障碍面板的全部
             * 9 行、所有分支选项/历史/时间线条目与「上一窗/下一窗」翻窗按钮在 Rust 侧都是
             * {@code bounds: null}——不回退就一个都划不到。
             *
             * <p>{@link HitTester} 仍然只认原始 {@code bounds}：触摸探索的命中不受回退影响，
             * 不会因为回退矩形把整屏都算成某个节点的命中区。
             *
             * @param out 长度 4 的输出 {@code [left, top, right, bottom]}
             * @return 用了节点自己的边界返回 {@code true}；回退到宿主矩形返回 {@code false}
             */
            static boolean resolveBounds(int[] bounds, int hostLeft, int hostTop,
                                         int hostRight, int hostBottom, int[] out) {
                if (bounds != null && bounds.length == 4
                        && bounds[2] > bounds[0] && bounds[3] > bounds[1]) {
                    out[0] = hostLeft + bounds[0];
                    out[1] = hostTop + bounds[1];
                    out[2] = hostLeft + bounds[2];
                    out[3] = hostTop + bounds[3];
                    return true;
                }
                // 宽高至少 1px：宿主还没量出尺寸时也绝不能交出空矩形。
                out[0] = hostLeft;
                out[1] = hostTop;
                out[2] = Math.max(hostRight, hostLeft + 1);
                out[3] = Math.max(hostBottom, hostTop + 1);
                return false;
            }

            /** 唯一的非点击动作；有两个以上就不猜（滑块同时声明增减，双击它没有意义）。 */
            String singleNonClickAction() {
                String only = null;
                for (String action : actions) {
                    if (ActionRouter.NAME_CLICK.equals(action)) continue;
                    if (only != null) return null;
                    only = action;
                }
                return only;
            }

            /**
             * 读屏实际会念出来的文本。
             *
             * <p>TalkBack 的 {@code contentDescription} 会盖掉 {@code text}，所以两者不能各放一半；
             * 这里合成一段交给 {@code setText}。开关的「开启/关闭」由 {@code checked} 负责，
             * 再念一遍 {@code value} 会读成「开启 已开启」。
             */
            String spoken() {
                StringBuilder out = new StringBuilder(label);
                if (!value.isEmpty() && toggled == null) {
                    if (out.length() > 0) out.append('，');
                    out.append(value);
                }
                if (!desc.isEmpty()) {
                    if (out.length() > 0) out.append('，');
                    out.append(desc);
                }
                return out.toString();
            }

            @SuppressWarnings("unchecked")
            private static int[] bounds(Object value) {
                if (!(value instanceof List)) return null;
                List<Object> items = (List<Object>) value;
                if (items.size() != 4) return null;
                int[] out = new int[4];
                for (int i = 0; i < 4; i++) {
                    Integer number = integer(items.get(i));
                    if (number == null) return null;
                    out[i] = number.intValue();
                }
                return out;
            }

            @SuppressWarnings("unchecked")
            private static long[] ids(Object value) {
                if (!(value instanceof List)) return EMPTY_LONGS;
                List<Object> items = (List<Object>) value;
                long[] out = new long[items.size()];
                int count = 0;
                for (Object item : items) {
                    Long id = Json.id(item);
                    if (id == null) continue;
                    out[count++] = id.longValue();
                }
                return count == out.length ? out : Arrays.copyOf(out, count);
            }

            @SuppressWarnings("unchecked")
            private static String[] strings(Object value) {
                if (!(value instanceof List)) return EMPTY_STRINGS;
                List<Object> items = (List<Object>) value;
                String[] out = new String[items.size()];
                int count = 0;
                for (Object item : items) {
                    if (!(item instanceof String)) continue;
                    out[count++] = (String) item;
                }
                return count == out.length ? out : Arrays.copyOf(out, count);
            }
        }
    }

    /** 触摸探索命中：面积优先，父容器的整屏边界绝不能把底下的按钮吞掉。 */
    static final class HitTester {
        private HitTester() {}

        /**
         * @param x 快照 {@code bounds} 同一坐标空间的横坐标（窗口物理像素）
         * @param y 同上
         * @return 命中节点的虚拟 id；没有任何节点覆盖该点时返回 {@link View#NO_ID}
         */
        static int hit(Snapshot snapshot, int x, int y) {
            if (snapshot == null || snapshot.empty) return View.NO_ID;
            Snapshot.Node best = null;
            long bestArea = 0;
            for (Snapshot.Node node : snapshot.nodes()) {
                int[] bounds = node.bounds;
                if (bounds == null) continue;
                long width = (long) bounds[2] - bounds[0];
                long height = (long) bounds[3] - bounds[1];
                if (width <= 0 || height <= 0) continue;
                if (x < bounds[0] || x >= bounds[2] || y < bounds[1] || y >= bounds[3]) continue;
                long area = width * height;
                if (best == null || better(node, area, best, bestArea)) {
                    best = node;
                    bestArea = area;
                }
            }
            return best == null ? View.NO_ID : best.virtualId;
        }

        private static boolean better(Snapshot.Node candidate, long candidateArea,
                                      Snapshot.Node current, long currentArea) {
            if (candidateArea != currentArea) return candidateArea < currentArea;
            if (candidate.depth != current.depth) return candidate.depth > current.depth;
            boolean candidateInteractive = candidate.interactive();
            if (candidateInteractive != current.interactive()) return candidateInteractive;
            return candidate.id < current.id;
        }
    }

    /** Android 动作 → 回传 Rust 的紧凑编码。 */
    static final class ActionRouter {
        /** 与 {@code src/a11y/android.rs} 的 {@code ACTION_*} 一一对应，数值只增不改。 */
        static final int CLICK = 0;
        static final int INCREMENT = 1;
        static final int DECREMENT = 2;
        static final int SCROLL_UP = 3;
        static final int SCROLL_DOWN = 4;
        static final int NO_CUSTOM_ACTION = -1;

        static final String NAME_CLICK = "click";
        static final String NAME_INCREMENT = "inc";
        static final String NAME_DECREMENT = "dec";
        static final String NAME_SCROLL_UP = "scroll_up";
        static final String NAME_SCROLL_DOWN = "scroll_down";

        /**
         * 自定义动作必须抬到高位再交给 Android：Rust 的 {@code custom_action} 用的是 1..=12，
         * 而 1 / 2 / 4 / 8 在框架里是 {@code ACTION_FOCUS} / {@code ACTION_CLEAR_FOCUS} /
         * {@code ACTION_SELECT} / {@code ACTION_CLEAR_SELECTION}，直接透传会被读屏当成标准动作。
         */
        static final int CUSTOM_BASE = 0x01000000;
        static final int CUSTOM_MIN = 1;
        static final int CUSTOM_MAX = 12;

        // Android 标准动作是编译期常量，javac 会内联：宿主机单测可以直接引用。
        private static final int ANDROID_CLICK = AccessibilityNodeInfo.ACTION_CLICK;
        private static final int ANDROID_SCROLL_FORWARD = AccessibilityNodeInfo.ACTION_SCROLL_FORWARD;
        private static final int ANDROID_SCROLL_BACKWARD = AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD;

        private ActionRouter() {}

        static int customActionId(int customId) {
            return CUSTOM_BASE + customId;
        }

        static boolean isCustomAction(int androidAction) {
            return androidAction > CUSTOM_BASE && androidAction <= CUSTOM_BASE + CUSTOM_MAX;
        }

        static int customIdOf(int androidAction) {
            return androidAction - CUSTOM_BASE;
        }

        static int codeOf(String name) {
            if (NAME_CLICK.equals(name)) return CLICK;
            if (NAME_INCREMENT.equals(name)) return INCREMENT;
            if (NAME_DECREMENT.equals(name)) return DECREMENT;
            if (NAME_SCROLL_UP.equals(name)) return SCROLL_UP;
            if (NAME_SCROLL_DOWN.equals(name)) return SCROLL_DOWN;
            return -1;
        }

        /**
         * @return {@code {动作编码, 自定义动作 id}}；{@code null} 表示这条动作不该回传 Rust
         */
        static int[] route(Snapshot.Node node, int androidAction) {
            if (node == null || node.disabled) return null;
            if (isCustomAction(androidAction)) {
                int customId = customIdOf(androidAction);
                if (customId < CUSTOM_MIN || customId > CUSTOM_MAX || !node.hasCustom(customId)) return null;
                return new int[]{CLICK, customId};
            }
            if (androidAction == ANDROID_CLICK) {
                if (node.hasAction(NAME_CLICK)) return new int[]{CLICK, NO_CUSTOM_ACTION};
                // 「下一窗」这类只声明滚动的按钮：读屏的双击必须落到它唯一声明的动作上，
                // 否则玩家双击「下一窗」毫无反应。
                String only = node.singleNonClickAction();
                if (only == null) return null;
                return new int[]{codeOf(only), NO_CUSTOM_ACTION};
            }
            if (androidAction == ANDROID_SCROLL_FORWARD) return first(node, NAME_SCROLL_DOWN, NAME_INCREMENT);
            if (androidAction == ANDROID_SCROLL_BACKWARD) return first(node, NAME_SCROLL_UP, NAME_DECREMENT);
            return null;
        }

        private static int[] first(Snapshot.Node node, String primary, String fallback) {
            if (node.hasAction(primary)) return new int[]{codeOf(primary), NO_CUSTOM_ACTION};
            if (node.hasAction(fallback)) return new int[]{codeOf(fallback), NO_CUSTOM_ACTION};
            return null;
        }

        /**
         * {@code ACTION_SET_PROGRESS}（绝对定位）只能折算成一次增减：Rust 侧的滑块只接受
         * {@code Increment} / {@code Decrement}。当前值读不出来或两边单位对不上时一律拒绝，
         * 绝不猜方向——猜错方向等于替玩家改错设置。
         */
        static int[] routeProgress(Snapshot.Node node, float target) {
            if (node == null || node.disabled) return null;
            if (!node.hasAction(NAME_INCREMENT) || !node.hasAction(NAME_DECREMENT)) return null;
            Float current = leadingNumber(node.value);
            if (current == null) return null;
            if (target > current.floatValue()) return new int[]{INCREMENT, NO_CUSTOM_ACTION};
            if (target < current.floatValue()) return new int[]{DECREMENT, NO_CUSTOM_ACTION};
            return null;
        }

        /** 只接受「纯数字」或「数字 + %」：任何其它后缀都说明两边单位对不上。 */
        static Float leadingNumber(String text) {
            if (text == null) return null;
            String trimmed = text.trim();
            int end = 0;
            boolean dot = false;
            while (end < trimmed.length()) {
                char c = trimmed.charAt(end);
                if (c >= '0' && c <= '9') {
                    end++;
                    continue;
                }
                if (c == '.' && !dot && end > 0) {
                    dot = true;
                    end++;
                    continue;
                }
                break;
            }
            if (end == 0) return null;
            if (end < trimmed.length() && trimmed.charAt(end) != '%') return null;
            try {
                return Float.valueOf(Float.parseFloat(trimmed.substring(0, end)));
            } catch (NumberFormatException unreadable) {
                return null;
            }
        }
    }

    /** 实时播报通路：Android 上只留一条。 */
    static final class LivePolicy {
        private LivePolicy() {}

        /**
         * 一律不挂 LiveRegion。
         *
         * <p>Rust 每条播报都单独走 {@code announceAccessibility}，同时语义树里的
         * {@code LIVE_ANNOUNCER} 节点也带着同一段文本。两条通路一起开，TalkBack 会把
         * 同一句话念两遍。播报只留 {@code announceForAccessibility} 这一条通路，
         * 播报器节点仍然留在树里供玩家浏览。
         */
        static int liveRegion(Snapshot.Node node) {
            return View.ACCESSIBILITY_LIVE_REGION_NONE;
        }
    }

    // ───────────────────────────── Android 壳 ─────────────────────────────

    private final GameActivity activity;
    /** {@code attach()} 里才取：Activity 的字段初始化器跑在 {@code attachBaseContext} 之前。 */
    private AccessibilityManager manager;
    private final VirtualIds ids = new VirtualIds();
    private final Provider provider = new Provider();
    private final Rect rect = new Rect();
    private final int[] origin = new int[2];
    private final AccessibilityManager.TouchExplorationStateChangeListener touchListener =
            new AccessibilityManager.TouchExplorationStateChangeListener() {
                @Override public void onTouchExplorationStateChanged(boolean enabled) {
                    refresh();
                }
            };
    private final AccessibilityManager.AccessibilityStateChangeListener stateListener =
            new AccessibilityManager.AccessibilityStateChangeListener() {
                @Override public void onAccessibilityStateChanged(boolean enabled) {
                    refresh();
                }
            };

    private Snapshot snapshot = Snapshot.empty();
    private int accessibilityFocus = View.NO_ID;
    private int hoverId = View.NO_ID;
    private int setProgressAction;
    /** -1 = 还没通知过 Rust；0 = 已通知关闭；1 = 已通知开启。 */
    private int reported = -1;
    private boolean active;
    private boolean listening;
    private String latestTree;
    private boolean treePending;

    AccessibilityHost(GameActivity activity) {
        super(activity);
        this.activity = activity;
        // 构造期只做纯 View 状态：Activity 的字段初始化器跑在 attachBaseContext 之前，
        // 这里绝不能碰 getSystemService / getWindow。
        setWillNotDraw(true);
        setFocusable(false);
        setClickable(false);
        setLongClickable(false);
        // 休眠态：整棵宿主视图不存在于屏幕上，不拦截任何触摸与手势。
        setVisibility(GONE);
    }

    /** 挂到 {@code android.R.id.content} 顶层：SurfaceView 之上、Dialog 之下。 */
    void attach(ViewGroup parent) {
        if (manager == null) manager = activity.getSystemService(AccessibilityManager.class);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_YES);
        parent.addView(this, new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        if (!listening && manager != null) {
            listening = true;
            manager.addTouchExplorationStateChangeListener(touchListener);
            manager.addAccessibilityStateChangeListener(stateListener);
        }
        refresh();
    }

    void detach() {
        if (listening && manager != null) {
            listening = false;
            manager.removeTouchExplorationStateChangeListener(touchListener);
            manager.removeAccessibilityStateChangeListener(stateListener);
        }
        applyActivation(false);
    }

    /** 每次读屏状态回调与 {@code onResume()} 都重算一遍：进程可能被换过读屏。 */
    void refresh() {
        if (manager == null) return;
        applyActivation(ActivationPolicy.shouldActivate(
                manager.isTouchExplorationEnabled(),
                manager.getEnabledAccessibilityServiceList(AccessibilityServiceInfo.FEEDBACK_SPOKEN)));
    }

    /** 丢掉整棵树与所有焦点/悬停状态。必须在 UI 线程上调用。 */
    private void resetTree() {
        snapshot = Snapshot.empty();
        accessibilityFocus = View.NO_ID;
        hoverId = View.NO_ID;
        synchronized (this) {
            latestTree = null;
            treePending = false;
        }
    }

    /**
     * 清空整棵树并通知读屏。
     *
     * <p>Rust 停用无障碍（玩家在面板里把输出模式切到「关闭」，或读屏被关掉）时必须走这里：
     * 只在 Rust 侧停用而不清 Java 侧的树，TalkBack 会永久停在一棵已经作废的面板树上，
     * 焦点还在、点哪都不动——玩家被困在一个点不动的幽灵面板里。
     */
    void clearTree() {
        synchronized (this) {
            latestTree = null;
            treePending = false;
        }
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                boolean had = !snapshot.empty;
                resetTree();
                if (had && active) {
                    send(hostEvent(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED,
                            AccessibilityEvent.CONTENT_CHANGE_TYPE_SUBTREE));
                }
            }
        });
    }

    private void applyActivation(boolean next) {
        if (next != active) {
            active = next;
            setVisibility(next ? VISIBLE : GONE);
            if (!next) resetTree();
        }
        // 只在真的变化时通知 Rust：重复的 a11y_activate 会把正在用的面板重置掉。
        int value = next ? 1 : 0;
        if (reported != value) {
            reported = value;
            GameActivity.a11yScreenReaderState(next);
        }
    }

    boolean isActive() {
        return active;
    }

    /** Rust 每帧在脏变更时推来的整页快照（工作线程）。合并成一次 UI 线程刷新。 */
    void updateTree(String json) {
        if (json == null || json.isEmpty()) return;
        synchronized (this) {
            latestTree = json;
            if (treePending) return;
            treePending = true;
        }
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                flushTree();
            }
        });
    }

    private void flushTree() {
        String json;
        synchronized (this) {
            json = latestTree;
            latestTree = null;
            treePending = false;
        }
        if (json == null || !active) return;
        Snapshot next = Snapshot.parse(json, ids);
        if (next.empty) return;
        Snapshot previous = snapshot;
        snapshot = next;
        // 焦点与悬停可能已经不在新树里：不清掉的话 TalkBack 会去聚焦一个不存在的节点。
        if (next.nodeForVirtualId(accessibilityFocus) == null) accessibilityFocus = View.NO_ID;
        if (next.nodeForVirtualId(hoverId) == null) hoverId = View.NO_ID;
        boolean pageChanged = previous.empty
                || previous.view != next.view
                || previous.modal != next.modal
                || !previous.title.equals(next.title);
        if (pageChanged) {
            AccessibilityEvent event = hostEvent(AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED, 0);
            event.setContentDescription(next.title);
            send(event);
        } else {
            send(hostEvent(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED,
                    AccessibilityEvent.CONTENT_CHANGE_TYPE_SUBTREE));
        }
    }

    /**
     * 触发读屏播报。树里的播报器节点由 Rust 的整页快照同步更新；
     * 语音只走这一条通路（见 {@link LivePolicy}）。
     */
    void announce(String text, boolean assertive) {
        if (text == null || text.isEmpty()) return;
        final String spoken = text;
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                // 先把待定的树落地：读屏要按新树念，不能拿上一帧的节点。
                flushTree();
                if (!active || spoken.isEmpty()) return;
                announceForAccessibility(spoken);
            }
        });
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        // 永不阻断普通点击：宿主只是给读屏看的透明层。
        return false;
    }

    @Override
    public boolean dispatchHoverEvent(MotionEvent event) {
        if (!active) return super.dispatchHoverEvent(event);
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_HOVER_EXIT) {
            updateHover(View.NO_ID);
            return true;
        }
        if (action == MotionEvent.ACTION_HOVER_ENTER || action == MotionEvent.ACTION_HOVER_MOVE) {
            // 宿主铺满 android.R.id.content，局部原点即窗口原点；仍然换算一次，
            // 免得将来宿主不再铺满时静默点错位置。
            getLocationInWindow(origin);
            updateHover(HitTester.hit(snapshot,
                    Math.round(event.getX()) + origin[0],
                    Math.round(event.getY()) + origin[1]));
            return true;
        }
        return super.dispatchHoverEvent(event);
    }

    private void updateHover(int next) {
        if (next == hoverId) return;
        int previous = hoverId;
        hoverId = next;
        if (previous != View.NO_ID) sendVirtualEvent(previous, AccessibilityEvent.TYPE_VIEW_HOVER_EXIT);
        if (next != View.NO_ID) sendVirtualEvent(next, AccessibilityEvent.TYPE_VIEW_HOVER_ENTER);
    }

    @Override
    public AccessibilityNodeProvider getAccessibilityNodeProvider() {
        return active ? provider : null;
    }

    // android-35 的 View 把它声明成 public；API 24 上是 protected——放宽访问权限对两者都合法。
    @Override
    public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
        super.onInitializeAccessibilityNodeInfo(info);
        info.setClassName("android.widget.FrameLayout");
        int root = snapshot.rootVirtualId();
        if (active && root != Snapshot.INVALID) info.addChild(this, root);
    }

    private final class Provider extends AccessibilityNodeProvider {
        @Override
        public AccessibilityNodeInfo createAccessibilityNodeInfo(int virtualViewId) {
            if (!active) return null;
            if (virtualViewId == HOST_VIEW_ID) return hostNode();
            Snapshot.Node node = snapshot.nodeForVirtualId(virtualViewId);
            return node == null ? null : nodeInfo(node, virtualViewId);
        }

        @Override
        public boolean performAction(int virtualViewId, int action, Bundle args) {
            return performNodeAction(virtualViewId, action, args);
        }

        @Override
        public AccessibilityNodeInfo findFocus(int focus) {
            if (focus != AccessibilityNodeInfo.FOCUS_ACCESSIBILITY) return null;
            if (accessibilityFocus == View.NO_ID) return null;
            return createAccessibilityNodeInfo(accessibilityFocus);
        }
    }

    private AccessibilityNodeInfo hostNode() {
        AccessibilityNodeInfo info = AccessibilityNodeInfo.obtain(this);
        info.setPackageName(getContext().getPackageName());
        info.setClassName("android.widget.FrameLayout");
        info.setFocusable(false);
        info.setEnabled(true);
        info.setVisibleToUser(true);
        getLocationOnScreen(origin);
        rect.set(origin[0], origin[1], origin[0] + getWidth(), origin[1] + getHeight());
        info.setBoundsInScreen(rect);
        int root = snapshot.rootVirtualId();
        if (root != Snapshot.INVALID) info.addChild(this, root);
        return info;
    }

    private AccessibilityNodeInfo nodeInfo(Snapshot.Node node, int virtualViewId) {
        AccessibilityNodeInfo info = AccessibilityNodeInfo.obtain();
        info.setSource(this, virtualViewId);
        info.setPackageName(getContext().getPackageName());
        info.setClassName(classNameOf(node.role));
        info.setVisibleToUser(true);
        info.setEnabled(!node.disabled);
        // 有动作的节点按动作可聚焦；没有动作但念得出内容的节点（剧情正文、播报器、
        // 纯文本条目）同样必须可聚焦，否则 TalkBack 会整段跳过。
        boolean focusable = node.interactive() || node.isReadableFocusable();
        info.setFocusable(focusable);
        info.setSelected(Boolean.TRUE.equals(node.selected));
        info.setAccessibilityFocused(virtualViewId == accessibilityFocus);
        info.setLiveRegion(LivePolicy.liveRegion(node));
        if (node.toggled != null) {
            info.setCheckable(true);
            info.setChecked(node.toggled.booleanValue());
        }
        if (Build.VERSION.SDK_INT >= 28) info.setScreenReaderFocusable(focusable);

        boolean clickable = node.hasAction(ActionRouter.NAME_CLICK) || node.singleNonClickAction() != null;
        info.setClickable(clickable);
        info.setScrollable(node.hasAction(ActionRouter.NAME_SCROLL_UP)
                || node.hasAction(ActionRouter.NAME_SCROLL_DOWN));

        if (node.isContainer()) {
            // 容器的名字走 contentDescription：TalkBack 优先念它，容器本身不该抢走孩子的焦点。
            if (!node.label.isEmpty()) info.setContentDescription(node.label);
        } else {
            String spoken = node.spoken();
            if (!spoken.isEmpty()) info.setText(localized(spoken, node.lang));
        }

        int parent = snapshot.parentOf(virtualViewId);
        if (parent == HOST_VIEW_ID) info.setParent(this);
        else info.setParent(this, parent);
        for (int child : snapshot.childrenOf(virtualViewId)) info.addChild(this, child);

        if ("list".equals(node.role)) {
            int rows = node.collectionSize > 0 ? node.collectionSize : node.childVirtualIds.length;
            info.setCollectionInfo(AccessibilityNodeInfo.CollectionInfo.obtain(rows, 1, false));
        }
        if (node.pos != null && node.size != null) {
            info.setCollectionItemInfo(AccessibilityNodeInfo.CollectionItemInfo.obtain(
                    node.pos.intValue(), 1, 0, 1, false, Boolean.TRUE.equals(node.selected)));
        }

        info.addAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS);
        info.addAction(AccessibilityNodeInfo.ACTION_CLEAR_ACCESSIBILITY_FOCUS);
        if (clickable) info.addAction(AccessibilityNodeInfo.ACTION_CLICK);
        if (node.hasAction(ActionRouter.NAME_SCROLL_DOWN) || node.hasAction(ActionRouter.NAME_INCREMENT)) {
            info.addAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD);
        }
        if (node.hasAction(ActionRouter.NAME_SCROLL_UP) || node.hasAction(ActionRouter.NAME_DECREMENT)) {
            info.addAction(AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD);
        }
        for (int i = 0; i < node.customIds.length; i++) {
            info.addAction(new AccessibilityNodeInfo.AccessibilityAction(
                    ActionRouter.customActionId(node.customIds[i]), node.customLabels[i]));
        }

        // 缺 bounds 的节点必须回退到宿主矩形：空矩形会被 TalkBack 当成屏幕外节点跳过。
        // HitTester 仍只认原始 bounds，触摸探索命中不受回退影响。
        getLocationOnScreen(origin);
        int[] resolved = new int[4];
        Snapshot.Node.resolveBounds(node.bounds, origin[0], origin[1],
                origin[0] + getWidth(), origin[1] + getHeight(), resolved);
        rect.set(resolved[0], resolved[1], resolved[2], resolved[3]);
        info.setBoundsInScreen(rect);
        return info;
    }

    /** BCP-47 语言标注走 {@link LocaleSpan}：TalkBack 会在同一句话里切到对应语音。 */
    private CharSequence localized(String text, String lang) {
        if (lang == null || lang.isEmpty()) return text;
        Locale locale;
        try {
            locale = Locale.forLanguageTag(lang);
        } catch (RuntimeException unsupported) {
            return text;
        }
        if (locale.getLanguage().isEmpty()) return text;
        SpannableString spanned = new SpannableString(text);
        spanned.setSpan(new LocaleSpan(locale), 0, text.length(), 0);
        return spanned;
    }

    private static String classNameOf(String role) {
        if ("button".equals(role)) return "android.widget.Button";
        if ("switch".equals(role)) return "android.widget.Switch";
        if ("slider".equals(role)) return "android.widget.SeekBar";
        if ("list".equals(role)) return "android.widget.ListView";
        if ("status".equals(role) || "label".equals(role)) return "android.widget.TextView";
        if ("dialog".equals(role)) return "android.app.Dialog";
        if ("window".equals(role)) return "android.widget.FrameLayout";
        // tab 没有 TalkBack 认得准的类名；靠 selected 状态表达「当前页签」更安全。
        return "android.view.View";
    }

    private boolean performNodeAction(int virtualViewId, int action, Bundle args) {
        if (!active || virtualViewId == HOST_VIEW_ID) return false;
        Snapshot.Node node = snapshot.nodeForVirtualId(virtualViewId);
        if (node == null) return false;

        if (action == AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS) {
            if (accessibilityFocus == virtualViewId) return false;
            int previous = accessibilityFocus;
            accessibilityFocus = virtualViewId;
            if (previous != View.NO_ID) {
                sendVirtualEvent(previous, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED);
            }
            sendVirtualEvent(virtualViewId, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUSED);
            return true;
        }
        if (action == AccessibilityNodeInfo.ACTION_CLEAR_ACCESSIBILITY_FOCUS) {
            if (accessibilityFocus != virtualViewId) return false;
            accessibilityFocus = View.NO_ID;
            sendVirtualEvent(virtualViewId, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED);
            return true;
        }

        int[] routed;
        if (action == setProgressAction() && args != null
                && args.containsKey(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE)) {
            routed = ActionRouter.routeProgress(node,
                    args.getFloat(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE));
        } else {
            routed = ActionRouter.route(node, action);
        }
        if (routed == null) return false;
        GameActivity.a11yNodeAction(node.id, routed[0], routed[1]);
        return true;
    }

    private int setProgressAction() {
        if (setProgressAction == 0) {
            setProgressAction = AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_PROGRESS.getId();
        }
        return setProgressAction;
    }

    private AccessibilityEvent hostEvent(int type, int contentChangeTypes) {
        AccessibilityEvent event = AccessibilityEvent.obtain(type);
        event.setPackageName(getContext().getPackageName());
        event.setClassName("android.widget.FrameLayout");
        event.setSource(this);
        if (contentChangeTypes != 0) event.setContentChangeTypes(contentChangeTypes);
        return event;
    }

    private void sendVirtualEvent(int virtualViewId, int type) {
        AccessibilityEvent event = AccessibilityEvent.obtain(type);
        event.setPackageName(getContext().getPackageName());
        event.setSource(this, virtualViewId);
        send(event);
    }

    private void send(AccessibilityEvent event) {
        ViewParent parent = getParent();
        if (parent instanceof ViewGroup) {
            ((ViewGroup) parent).requestSendAccessibilityEvent(this, event);
        }
    }
}
