# android-runtime — 契约规范

一个 Rust 写的 Android 运行时：解析 APK、在 Unicorn 里执行 ARM64 原生库、用自研 DEX 执行器跑
Dalvik 字节码、用 Rust 实现 `android.*` 与 `java.*` 框架类。无头，不依赖 JVM。

**本文件是硬约束。** 任何违反都视为缺陷，不是「设计取舍」。

---

## 0. 三条不可协商的原则

### 0.1 fail-closed：未实现必须显式失败

任何未建模的类、方法、字段、导入、syscall、JNI 槽，一律返回 `Err`。
**不得返回 null / 0 / 空集合 / 空桩对象来让调用继续。**

理由：调用方依赖这个运行时做出正确的执行决策。静默返回 null 会让一段建立在缺失状态之上的
逻辑继续跑，最终得到一个「看起来正常」的结果——比崩溃危险得多。

反例（禁止）：

```rust
// 禁止：未建模的字段静默读 0
fn read_static_field(&self, class: &str, name: &str) -> u64 { 0 }

// 禁止：未实现的方法返回 null 让调用方继续
fn invoke(&mut self, target: &MemberRef) -> Result<u64, Error> { Ok(0) }
```

正例：

```rust
fn read_static_field(&self, class: &str, name: &str) -> Result<u64, Error> {
    self.classes.get(class)
        .and_then(|c| c.fields.get(name))
        .ok_or_else(|| Error::JavaFieldUnavailable { /* ... */ })
}
```

一个具体后果：**存储槽要么真实持有值，要么不存在。**
不要为了「字段布局完整」而写入占位 null，然后在读取时返回它。
如果一个字段的值在当前实现里无法真实构造，就**不要给它建存储槽**，
让读取路径显式失败（见 §2.3）。

### 0.2 显式输入：不读宿主，不硬编码

一切环境值必须由调用方通过 `configure_*` 显式给定。
**不得读取宿主的** 时区、Locale、环境变量、`/etc`、系统属性、当前时间、随机源、内存、CPU、UID。

未配置时读取必须报错，不得回落宿主值。

`memrchr` 从给定范围的末尾向前逐页查找，跨页时优先返回地址较大的匹配位置。 strrchr 将结尾零字节计入反向搜索，strspn 和 strcspn 按无符号字节集合计算前缀长度。

客体文件描述符的 fdsan 所有权标签属于描述符槽。交换时必须匹配原标签，关闭或被 dup2 替换后不沿用旧标签。dup 共享文件偏移量，拥有独立的标签。

启动样例接受 `writable_directories`，只在客体内存中创建可写目录。只读挂载和可写目录不得重合或互相包含，无论安装顺序如何。

客体可写文件的目录项和已打开的文件对象分开保存。同目录重命名、替换和删除后，原描述符继续访问原对象。各次打开共享内容，独立维护游标，dup 共享游标。删除后的空间在最后一个引用关闭时释放。

可写文件的顺序读取遵循共享偏移，定位读取独立于当前偏移。readv 在读取前校验向量总范围。

追加写的共享偏移按实际文件末尾更新，零长度写不移动游标，达到大小限制前保留可写前缀。

pwrite、pwrite64 和系统调用 68 使用独立偏移。追加模式按客体 Linux 语义写入末尾，同样不改变共享游标。

ftruncate 与 ftruncate64 通过描述符调整可写普通文件长度，扩展部分补零，不移动共享游标。负长度、无效描述符和不可写对象按内核顺序报错。

文件读取使用客体 IOException 和 FileNotFoundException 的受检异常继承链。ErrnoException 保留系统调用名与 errno 的字段声明，不提供无参或仅字符串的构造器。

`FileInputStream(String)` 从客体文件系统打开路径，支持 read(byte[], int, int) 和 close。已知缺失与未建模路径分开处理，流仅关闭自身拥有的描述符，拒绝误用已复用的槽位。 CloseGuard 分别管理各个实例的开启和关闭，未实现的自定义追踪器回调显式报错。

从 FileInputStream 构造的 InputStreamReader 使用默认 UTF-8 解码。BufferedReader 的默认缓冲区支持跨块多字节字符和 CR、LF、CRLF 行尾，readLine 在没有剩余字符时返回 null。close 级联且允许重复调用。

已确立的显式输入（现有 API 签名不得变更语义）：

| API | 语义 |
| --- | --- |
| `configure_clock(realtime, monotonic)` | 客体墙钟与单调钟。未配置则 `nanoTime`/`currentTimeMillis` 不得走宿主 |
| `configure_guest_named_timezone(name)` | 使用内置 IANA 2025b 数据按时间点求偏移，未知名称报错。与固定偏移互相替换 |
| `configure_guest_fixed_timezone(seconds)` | 客体时区，±18h 固定偏移。未配置读取报 `JavaDateEnvironmentUnavailable` |
| `configure_java_format_locale(constant)` | `Locale.getDefault(Category.FORMAT)`。只接受内建常量，未知常量报错 |
| `configure_use_round_icon(enabled)` | 配置一次系统圆形图标策略。仅在选择会改变应用图标时必需，两个原始资源 ID 保留 |
| `configure_application_uid(uid)` | 客体 UID |
| `configure_application_gid(gid)` | 客体主组，与 UID 独立。当前进程无身份切换，真实、有效和保存的组 ID 相同 |
| `configure_android_id(id)` | `Settings.System` 的 android_id |
| `configure_primary_storage(pkg, user, path)` | 主卷路径 |
| `configure_memory(total_kb, available_kb)` | `/proc/meminfo` |
| `configure_proc_version(line)` | 客体 `/proc/version` 的完整单行文本，不带末尾换行。只绑定一次，打开时附加换行，各描述符独立读取 |
| `configure_cpu_frequencies(min, max)` | CPU 频率 |
| `configure_soc_node(name, value)` | `/sys/devices/soc0/*` |
| `configure_ipv6_interfaces(list)` | `/proc/net/if_inet6` |
| `configure_filesystem_statistics(path, stat)` | `statfs` 结果 |
| `configure_display_properties(density, ...)` | 显示密度 |
| `configure_service_cache_slots(n)` | `ContextImpl` 服务缓存长度 |
| `configure_app_trace_enabled(bool)` | 指定客体 TRACE_TAG_APP 是否启用。示例显式关闭。未配置标签或需要实际写入跟踪事件时报错 |
| `register_missing_cached_service(name)` | 明确指定已绑定槽位对应的服务不存在。普通应用查询时记录客体警告、通知等待者并返回 null，后续查询可重试。未配置的服务继续报错 |
| `configure_debug_store_enabled(bool)` | `LoadedApk` 和 `BroadcastReceiver` 的 `DEBUG_STORE_ENABLED`，在两者初始化前提供 |
| `configure_hardware_timeout(Option<i32>)` | 超时倍率 |
| `configure_queue_mode(build, ...)` | 消息队列构造方式 |
| `configure_java_properties(plan)` / `bind_java_startup(inputs)` | Java 启动属性 |
| `configure_java_file_properties(...)` | `java.io.File` 目录 |

三条随机源必须**互相独立**，各用各的算法，不得共用一个全局 RNG：

- Java `java.util.Random`：48 位 LCG。`Math.random()` 首次调用时才初始化内部类的静态 Random 生成器，后续复用并取 nextDouble。
- libc `rand`：bionic NetBSD TYPE_3，seed-1
- `/dev/urandom`：宿主 OS 熵源

### 0.3 不伪造：不为了「跑通」而造值

- 未实现的依赖 → 显式失败。
- 不确定语义 → 查 AOSP 源码，不猜。
- 不写「测试专用」的生产代码路径。
- 宿主回调（`register_*_callback`）必须由调用方显式注册，**不注册就保持失败**，不得内置默认答案。

---

## 1. 定位

```
android-runtime/          上游，通用，不含任何特定应用的痕迹
  crates/android-apk      APK / DEX / resources.arsc 解析
  crates/android-fs       虚拟文件系统
  crates/android-emu      ARM64 仿真内核 + DEX 执行器 + JNI + 框架类
```

下游项目通过 git 依赖引上游，**单向拉取**，不往上游推。

---

## 2. VM 数据模型（不可变更）

这一节是接口的地基。变更它会让所有下游调用失效。

### 2.1 实例

对象句柄是 `u64`，**不是**数组索引。实例存储是 `HashMap<u64, Instance>`：

```rust
pub struct Instance {
    pub class: String,                 // JVM 内部记法，如 "java/lang/String"
    pub construction: Construction,
    pub finalizer: Option<u64>,
    pub identity_hash: Option<u32>,
    pub constructed_owners: HashSet<String>,
    pub fields: HashMap<FieldKey, Value>,
}

// FieldKey = (声明类, 字段名, 描述符)
type FieldKey = (String, String, String);
```

**字段键必须含声明类。** 同名字段在不同父类层级会各自存在，
只按 `(name, descriptor)` 键会丢继承链上的同名遮蔽。

句柄 0 保留为 null。已分配但未发布的句柄不得泄漏给 DEX 代码。

### 2.2 构造状态机（四态，不可省）

```rust
pub enum Construction {
    Allocated,       // 存储已建立，未跑 <init>
    Running(u32),    // <init> 正在 tid 上执行
    Failed,          // <init> 抛了异常
    Complete,        // <init> 正常返回
}
```

规则：

- R8 内联构造器可对新分配的 DEX 子类直接调用 `Object.<init>()V`。必须验证完整的 DEX 继承链，不可跳过框架父类构造器。 保留的 DEX 构造器也可内联中间 DEX 父类，直接调用一次 Object 构造器。只登记实际执行的构造器。
- 新分配的枚举子类允许内联调用受保护的 `Enum(String, int)`，校验 DEX 父链与调用方权限后保存原名称引用和有符号序号。 DEX 和 JNI 可通过 Enum.name 与 ordinal 读取已构造实例的相同字段。 Enum.compareTo(Enum) 按声明类校验后返回序号差，对 null 和异类分别抛出客体异常。
- `Allocated` 的实例**不得**被普通 DEX 代码当完整对象使用。
  只有宿主发起的 native 调用可以拿它当 receiver。
- `Running(tid)` 只允许 `tid` 线程重入（构造器委托 / 父类构造器）。
- `Failed` 不可重试，且已写入的字段必须保留。
- 虚分派前必须检查 receiver 状态，状态不符则报错，不得静默放行。

`Character.isWhitespace(char)` 与 `isSpaceChar(char)` 按 Android 的 BMP 规则判断。类初始化发布 char 类型镜像和方向表。

`CharSequence.length()` 支持 DEX 接口调用的普通和范围寄存器形式。String 按 UTF-16 单元计数，其他接收者走虚分派。 charAt 按有符号索引读取 UTF-16 单元。String 越界时 DEX 和 JNI 均产生包含长度与索引的 StringIndexOutOfBoundsException。 String.substring 和 subSequence 的完整区间复用原引用，其他合法区间按 UTF-16 单元复制。

`String.indexOf` 和 `lastIndexOf` 支持字符串及 Unicode 码点参数、可选起始索引，结果按 UTF-16 单元定位，保留孤立代理项。`compareTo` 按 UTF-16 单元比较；`compareToIgnoreCase` 和 `equalsIgnoreCase` 使用 Android 16 的逐字符简单大小写映射，后者对 null 返回 false。`concat` 在参数为空串时复用接收者，其他情况建立新字符串并检查虚拟机长度限制。`intern` 在当前虚拟机内按完整 UTF-16 内容返回规范引用，首次显式驻留可登记接收者自身。

`String.substring(int)`、`getChars`、`codePointAt`、`codePointBefore`、`codePointCount` 和 `offsetByCodePoints` 按 UTF-16 单元处理边界与代理对；String 作为 `Comparable` 调用时支持 `compareTo(Object)` bridge，`replace(char, char)` 支持逐单元替换，`regionMatches` 支持忽略大小写重载。`copyValueOf(char[])` 与 `valueOf(char[])` 共用字符数组读取路径。`codePoints`、`getBytes(String)`、正则方法、CharSequence 替换、大小写转换及 `format(Locale, ...)` 已声明但明确报告未建模。

`String.contains(CharSequence)` 先执行参数的 `toString`，再搜索其实际字符串内容。`contentEquals` 支持 CharSequence 与 StringBuffer 两个重载：字符串和构造完成的 StringBuilder、StringBuffer 按实际内容比较，其他 CharSequence 经接口调用 length 和 charAt。空参数抛出客体 NullPointerException，未实现的依赖继续显式失败。

`StringBuffer()` 初始化独立的字符存储，支持 append(String)、length 和 toString。String 的 contains、contentEquals 及 StringBuffer 自身的上述方法在读取或修改缓冲区前检查客体监视器；其他线程持有锁或需要监视器膨胀时显式停止，不绕过同步。字符串快照保留 UTF-16 单元，后续追加不改变已返回的字符串。

客体 `System.loadLibrary` 对未启用托管加载的应用类加载器抛客体 `UnsatisfiedLinkError`，可由 DEX `catch (Throwable)` 捕获，错误文本包含客体解析出的库路径。调用方可在绑定 APK 类加载器前预加载宿主 JNI 库，再启用同一 loader 的已安装 APK 库加载。已映射的库按库名和内容校验后复用原模块，`JNI_OnLoad` 只执行一次；不把模块映射转交给其他 loader。

`Process.getStartUptimeMillis()` 和 `getStartElapsedRealtime()` 返回首次 `configure_clock` 提供的客体单调时钟起点（毫秒）；客体时钟未配置时显式失败。当前模型没有独立 suspend 计时，因此两者共用该输入。`setThreadPriority(int)` 和 `setThreadPriority(int,int)` 更新客体 pthread nice 值，限定 Linux -20 到 19，且只接受本 VM 的存活线程；无效优先级抛 IllegalArgumentException，无效线程抛 SecurityException。请求启动时刻与 zygote 启动时刻、客体 CPU 消耗尚无对应输入或计量模型，仍显式失败。

无参 `ReentrantReadWriteLock` 的非公平读写视图共享同步器，支持 lock、无参 tryLock 和 unlock。保存线程持有次数，支持重入和写锁降级。需要阻塞入队时显式停止。

`AtomicBoolean.getAndSet` 通过已绑定的 VALUE 句柄交换客体 volatile 字段，在读写之间不触发回调或调度。

内部 ThreadLocal.withInitial 共用供应器登记逻辑。供应器为 null 时先分配线程本地哈希，再抛出空指针异常。

`AtomicReference()` 初始化指向 Object 字段的静态 VALUE 句柄，实例初值为 null。 get 读取 volatile 引用。compareAndSet 校验字段句柄并按引用身份比较，比较与写回之间不让出执行权。

`Engine::new_rate_limiting_cache` 和 `rate_limited_value` 使用客体时钟、限额与随机偏移。回调重入时用引用比较交换保留胜出的条目。

`WeakReference(Object)` 写入引用目标并保持队列为空，尚无自动清除和入队行为。 无并发回收时，Reference.get 使用当前 volatile 引用值。

`Integer.parseInt(String)` 和指定进制的重载按 UTF-16 单元识别数字、正负号与字母，支持 2 到 36 进制。非法输入、溢出或无效进制抛出客体 NumberFormatException。

`ArrayList(Collection)` 调用来源集合的 `toArray()`。除精确 ArrayList 的新数组外，非空结果复制到独立的 Object 数组，空集合使用框架空存储。

`ArrayList.addAll(Collection)` 先取得来源数组，再按新长度扩容。向自身追加时只复制原有元素。即使来源为空，调用也会递增一次 modCount 并返回 false。 size 和 isEmpty 读取逻辑长度，支持经 ArrayList、List 和 Collection 调用。 ArrayList 和 List 的 get 按逻辑长度检查索引，越界抛出客体 IndexOutOfBoundsException。

DEX 虚调用数组 `clone()` 保留运行时数组类型和长度。基本类型逐字节复制，引用类型复制元素引用，多维数组共享内层数组。

`Arrays.copyOf` 的两个引用数组重载保留原数组类型或使用指定的数组类。复制时只检查目标长度内的元素，扩展部分填 null。空引用、负长度和类型冲突按求值顺序抛出客体异常。

`Arrays.asList` 保留引用数组作为底层存储。无参 toArray 返回独立快照。在无兼容性覆盖的环境，目标 SDK 低于 35 时保留原组件类型，从 35 起返回 Object[]。模型化集合的虚分派按接收者实际类解析，因此以 `Iterable` 等超类型接口调用时仍能进入对应模型方法。客体应用子类可直接调用继承的 getApplicationInfo 读取目标 SDK。

`AbsListView.OnScrollListener` 声明三个滚动状态常量和两个抽象回调，可用于加载实现该接口的 DEX 类。视图构造与滚动事件分发未实现。

`Collections.singletonList` 保留唯一元素的引用，包括 null。支持 List.size、isEmpty 和独立迭代器的 hasNext、next，耗尽后抛出 NoSuchElementException。

`Collections.unmodifiableMap` 以原 Map 作为只读视图的底层对象，传入精确同类视图时复用，传入 null 抛出 NullPointerException。未实现只读视图的完整成员方法。

`HashMap(int)` 和 `LinkedHashMap(int)` 拒绝负容量，按二的幂计算初始阈值，延迟到首次写入时分配桶数组。 LinkedHashMap 继承的 put 与通过 Map 接口的写入共享同一份有序条目。 containsKey 能区分缺失键与空值，Class 键按客体镜像身份哈希。

LruCache(int) 校验正容量，建立按访问次序链接的空 LinkedHashMap。

ArrayList.remove(int) 返回指定位置的元素，移动后续引用、清空旧尾槽并更新修改计数。支持 List 入口。

Collections 的 EmptyList 支持 size 和 isEmpty，调用时检查实例与方法声明。

对直接继承 Object 或仅经过 APK 类的键，逐层检查 hashCode 与 equals。全部沿用 Object 实现时才按身份散列，覆盖任一方法时保留虚调用边界。

`LinkedHashSet` 的无参、容量和集合构造使用按插入顺序链接的 LinkedHashMap。集合构造先按来源长度确定容量，再按迭代顺序去重。支持 add、remove、contains、size、isEmpty，重复插入保持原顺序。键限 null、字符串和枚举，树化桶和访问顺序暂不支持。普通 HashSet 也支持删除，字符串按 UTF-16 内容比较，其他键使用对象标识。

HashSet 和 LinkedHashSet 支持独立的键迭代器。前者沿用虚拟机记录的插入顺序，后者读取双向链。next 检查结构版本，已修改时抛出 ConcurrentModificationException，正常耗尽时抛出 NoSuchElementException。

`ArrayMap()` 在调用方分配的对象上初始化可变空映射，复用 EmptyArray.INT 和 EmptyArray.OBJECT，与不可变空映射的键数组分开。

`TimeUnit` 的七个时间单位常量可供 JNI 与 DEX 读取。七种 to 系列换算按整数向零截断，溢出时饱和到 long 的边界。

`Executors.defaultThreadFactory()` 根据当前客体线程组创建工厂。工厂共享线程池序号，各自维护线程序号。创建工厂不启动线程。

launch_apk 在 onCreate 返回后单独调度最多 32 个 Java 线程。线程失败或仍有排队任务时返回错误。

SDK 线程探针检查父子线程身份、零调度额度、重复启动异常和退出后的状态。

DEX Thread.isAlive 在启动后、调度前已可观察到存活的客体线程，解绑后返回 false。

Thread.start 在默认栈配置下创建独立客体 pthread 和 JNI 环境，加入线程组后排队。宿主在没有活动调用帧时用 run_pending_java_threads(limit) 按启动顺序调度，每个线程运行到返回或出错。退出时解绑、通知等待者并释放栈，阻塞的解绑可以重试。当前不支持自定义 Java 栈、原生调用中嵌套启动或抢占式 Java 调度。

直接调用 Thread.run 在当前线程执行，支持 DEX 虚调用、接口与父类分派以及 JNI 虚调用和非虚调用。

Thread(Runnable) 使用当前客体线程的组、类加载器、优先级和守护状态。需要调用继承线程变量回调时明确停止。

clock_getres 使用单独配置的客体时钟分辨率。宿主调度时间仅用于模拟器内部等待。

时钟系统调用读取客体时间，区分原始系统调用与 libc 导入的错误返回。

ARM64 原始 futex 系统调用和 libc 导入共用等待机制，各自遵循对应的错误返回约定。

futex 重试优先消费已记录的唤醒或超时结果，避免再次读取可能已变化的等待字和时间参数。

pthread 条件等待先换算绝对截止时间。无可用时钟时保留互斥锁且不登记等待者。

Thread.join 的定时等待从原始客体时间起算，提前唤醒后再次检查目标存活状态和剩余等待时间。

首次生成对象身份哈希时用客体墙上时钟的整秒值初始化种子，随后保持同一序列。

Java 时间 API 读取显式配置的客体时钟。缺少时钟时返回 Clock 错误。

`Engine::system_cleaner` 复用 FinalizerReference 的引用队列。register_system_cleaner 将待清理引用与 Runnable 注册到循环链表，尚未执行垃圾回收和清理动作。

`LinkedBlockingQueue()` 初始化容量为 Integer.MAX_VALUE 的空队列，首尾共用初始哑节点，读写两侧有独立的锁和条件队列。

`Executors.newFixedThreadPool(int)` 创建具有固定核心和最大线程数、真实工作队列与同步状态的线程池。数量非正时抛出 IllegalArgumentException。构造时不预启动工作线程，尚未支持提交任务。 双参数重载保留传入的 ThreadFactory 引用，在校验线程数后拒绝空工厂。

`Executors.newSingleThreadExecutor` 的无参与指定工厂重载构造单线程池，返回委托包装对象，并为该对象注册引用底层池的清理动作。

`SparseBooleanArray()` 以零容量构造，初始大小为 0，键和值分别复用 EmptyArray.INT 与 EmptyArray.BOOLEAN。正容量的非填充内存分配尚未实现。

`JSONArray()` 为每个实例创建独立的空列表。`JSONArray(String)` 支持空数组、引号字符串、仅含引号键值的扁平对象及省略项。引号、注释、转义与 UTF-16 偏移采用 Android JSONTokener 规则。length 和 getString 读取真实列表，越界保留底层异常，尚未支持的元素类型显式失败。 opt 按下标返回对象原引用，越界或省略项返回 null。

`JSONArray(Collection)` 复制精确 ArrayList 中已支持的元素。空集合引用生成空数组，集合内的 Java null 包装成 JSONObject.NULL。`put(Object)` 保留字符串、JSONObject、JSONObject.NULL 或 Java null 的原引用，getString 与紧凑输出读取对象的当前内容。解析产生的省略项输出 null。

`JSONObject()` 为每个实例新建 LinkedHashMap。类初始化创建装箱的负零与共享的 JSONObject.NULL 对象。该哨兵对象的方法尚未实现。 put(String, Object) 支持字符串和 NULL，传入 Java null 删除键。按插入顺序输出紧凑 JSON，替换已有值不改变顺序。 optString 对缺失的键返回默认字符串，对显式 NULL 返回文本 null。

`Number` 声明 Android 16 的六个抽象数值转换方法。Integer、Long、Double 的 byte、short、int、long、float、double 转换按运行时接收者分派；Integer、Long 和 Double 都支持这六种转换。浮点值以原始位模式保存，Double.doubleValue 保留原始位模式。

`Comparable.compareTo(Object)` 是抽象接口声明。Integer 提供 erased bridge 调用，比较结果为 -1、0 或 1。单个顶层 DEX 入口共享最多 3,000,000 条指令的执行预算。

### 2.3 值

```rust
pub enum Value {
    Byte(i8), Short(i16), Char(u16), Int(i32), Long(i64),
    FloatBits(u32), DoubleBits(u64),   // 用位模式，避免 NaN 规范化差异
    Boolean(bool),
    Reference(u64),                    // 0 = null
}
```

浮点必须用**位模式**存储。`f32`/`f64` 的 `PartialEq` 在 NaN 上行为特殊，
且不同平台的规范化会改变位模式，下游对位敏感的计算会出错。

**不存未解析的 DEX 常量。** `Value::Reference` 必须指向已实体化的 String / Class 对象，
不得保留「待解析的字符串索引」。

### 2.4 类

```rust
pub struct RuntimeClass {
    pub definition: Arc<Class>,
    pub source: Option<Arc<Source>>,          // APK DEX 来源；引导类为 None
    pub bootstrap_shape: Option<Shape>,       // 引导类形状；APK 类为 None
    pub state: State,
    pub fields: HashMap<(String, String), Value>,   // 静态字段，按 (name, descriptor)
    pub static_values_applied: bool,
}

pub enum State {
    Uninitialized,
    Initializing(u32),   // 正在 tid 上跑 <clinit>
    Erroneous(u64),      // <clinit> 抛了异常
    FailureUnavailable,  // <clinit> 失败路径未建模
    Initialized,
}
```

**`source.is_none()` 明确表示引导类**（无 DEX 源码，方法体由 Rust 实现）。
`bootstrap_shape.is_none()` 表示 APK 类。这个区分被大量逻辑依赖，不要合并。

类初始化必须走真实状态机。声明查询（`getDeclaredMethod` 等）**不初始化类**；
`Class.forName(String)` 使用调用方加载器并初始化普通类。三参版按 initialize 决定是否初始化，显式 null 加载器仅查引导类。数组查询不初始化组件类。两参 `(String, ClassLoader)` 为兼容扩展，等价于三参版传 true。

### 2.5 寄存器

```rust
pub enum Register {
    Uninitialized,
    Word(u32),         // 单宽原始值
    Reference(u64),    // 引用
}
```

DEX 寄存器无类型，wide 占两个相邻寄存器。`Returned` 同理：

```rust
pub enum Returned { Void, Word(u32), Wide(u64), Reference(u64) }
```

DEX 单精度和双精度指令支持比较、取负、数值转换及两种编码的四则运算和余数。除零遵循浮点规则。转换到有符号整数时向零截断，越界饱和，NaN 转为 0。比较 NaN 时 cmpl 返回 -1，cmpg 返回 1。

类镜像的 `Class.toString()` 使用 `getName()` 的名称。接口加 `interface `，普通类和数组加 `class `，基本类型与 void 不加前缀。数组的 `isInterface()` 始终为 false。
引导类实例及其父类均未声明覆盖时，`Object.toString()` 以点分类名、`@` 和小写十六进制哈希值组合文本。默认 `Object.hashCode()` 和该文本共用实例的身份哈希。已有专用实现优先，未实现的显式覆盖保持报错。
`String.valueOf(float)` 在正规二次幂附近同时检查较大的十进制邻值，避免因两侧舍入区间不对称而输出多余数字。

---

## 3. 宿主入口（API 签名稳定）

下游只通过这些方法驱动运行时。**不得新增语义，不得改参数顺序。**

### 3.1 生命周期与加载

```rust
Engine::new() -> Result<Self, Error>
Engine::from_profile(contract: &Path, apk: &Path, device: &Path) -> Result<Self, Error>
Engine::initialize_profile(lib_dir: &Path, contract: &Path, apk: &Path, device: &Path, libraries: &[&str]) -> Result<Self, Error>
Engine::capture_with_java(lib_dir: &Path, contract: &Path, apk: &Path, libraries: &[&str]) -> Result<Registry, Error>
Engine::capture(lib_dir: &Path, libraries: &[&str]) -> Result<Registry, Error>
Engine::load_library(name: &str, bytes: &[u8]) -> Result<Module, Error>
Engine::load_jni_library(name: &str, bytes: &[u8]) -> Result<Module, Error>
Engine::run_onload(module: &Module) -> Result<(), Error>
Engine::bound_natives() -> Result<Registry, Error>
Engine::bound_native_declarations() -> Vec<(String, String, String, bool)>
```

三个批量加载入口都先从 `lib_dir` 加载 `libc++_shared.so`，再依次加载 `libraries` 中的其他库。列表中可以省略预加载库。例如，加载应用库 `libprobe.v1.so` 时传入 `&["libprobe.v1.so"]`。

`initialize_profile` 和 `capture_with_java` 要求列表中的每一项都是单个文件名。库名可以包含多个点，扩展名按 ASCII 忽略大小写，实际匹配 APK 的 `lib/arm64-v8a/` 条目时区分大小写。运行构造函数前，运行时逐一核对预加载库和应用库的内容。前者保留初始化后的引擎，后者只返回注册表。`capture` 用于不绑定 APK 的独立采集。

### 3.2 宿主进入 Java

```rust
/// 进入一个已通过 RegisterNatives 发布的 native 方法
Engine::call_bound_native(class, name, descriptor, receiver: Option<u64>, args: &[NativeArgument])
    -> Result<NativeReturn, Error>

/// 进入一个应用类的静态方法，走真实 DEX 帧
Engine::call_static_java(class, name, descriptor, args: &[NativeArgument])
    -> Result<NativeReturn, Error>

/// 进入一个应用类的实例方法，走真实 DEX 帧
Engine::call_instance_java(class, name, descriptor, receiver: u64, args: &[NativeArgument])
    -> Result<NativeReturn, Error>

/// 跑真实 DEX <init> 构造一个应用类实例
Engine::construct_native_receiver(class, args: &[NativeArgument]) -> Result<u64, Error>

/// 分配一个未构造的实例，给 native 调用当 receiver
Engine::allocate_native_receiver(class: &str) -> Result<u64, Error>

/// 分配一个未构造的抽象类/接口实例，给 native 调用当参数
Engine::allocate_native_argument(class: &str, allow_abstract: bool) -> Result<u64, Error>
```

**约束：**

- `call_instance_java` 的 receiver 必须 `Construction::Complete`。
  未构造的 receiver 被**拒绝**，不得默默接受——方法体可能读构造器本应设置的字段。
- `call_instance_java` 的覆盖选择是客体的：按 receiver 真实类层次 + `invoke-virtual`
  的访问规则解析。**宿主不得直接指定声明**，因此无法进入客体自己到不了的方法。
- `call_static_java` / `call_instance_java` 只接受应用类，引导类被拒。
- 参数个数、类型必须与描述符精确匹配。不符则报错，不做隐式转换。
- 返回值形状必须与声明一致。不符则报错，**不强制转换**。
- 宿主方法调用与 Application attach/onCreate 入口对逃逸异常返回 `Error::JavaExceptionReport`，
  保留原异常为 source 和既有 JNI pending 语义。只读提取实际类名、可用的 detailMessage 与栈，
  不执行客体覆盖的 getMessage。对象不可读时保留原错误。统一使用 `Error::uncaught_java_object()` 获取身份。
- 反射 `Method.invoke` 抛出的目标异常必须包成 `InvocationTargetException`，
  不得泄漏目标自身类型给调用方的 catch。

`Engine::set_static_field(class, name, descriptor, value: NativeArgument)` 仅允许已附加且无待处理异常的线程写入已初始化的公开应用类直接声明的 public static 非 final 字段。类名使用内部名，字段描述符必须精确匹配，引用必须可赋值。写入不会触发类初始化或创建字段。

### 3.3 宿主回调（显式注册）

```rust
Engine::register_static_callback(class, name, descriptor, result: HostCallbackResult) -> Result<(), Error>
Engine::register_instance_callback(class, name, descriptor, result: HostCallbackResult) -> Result<(), Error>

pub enum HostCallbackResult { Void, Boolean(bool), Int(i32), Long(i64), Reference(u64) }
```

- 声明的结果类型必须与答案匹配。
- 同一 API 签名注册两次是错误，后注册不得静默替换先注册。
- 对 `allocate_native_argument(class, true)` 的抽象类或接口句柄，JNI 虚调用优先使用显式注册的答案。未注册时按方法解析执行具体实现或接口默认方法。目标仍为抽象方法时报告 `unregistered instance callback: L类名;->方法名描述符`，不提供默认答案。通过接收者类取得的 `equals`、`hashCode`、`toString` 覆写方法也遵守此规则。

### 3.4 文件系统

```rust
Engine::mount_read_only(dir: &[u8], entries: impl IntoIterator<Item = (Vec<u8>, Arc<[u8]>)>) -> Result<(), Error>
Engine::mount_writable(dir: &[u8]) -> Result<(), Error>
Engine::mount_apk_snapshot(path: &str) -> Result<(), Error>
Engine::mount_apk_libraries(dir: &[u8]) -> Result<usize, Error>
Engine::seed_writable_file(path: &str, bytes: &[u8]) -> Result<(), Error>
Engine::seed_writable_directory(path: &str) -> Result<(), Error>
Engine::writable_file_bytes(path: &str) -> Option<Vec<u8>>
Engine::configure_guest_proc_file(path: &[u8], bytes: &[u8]) -> Result<(), Error>
Engine::configure_guest_process_file(pid: i32, leaf: &str, bytes: &[u8]) -> Result<(), Error>
Engine::configure_guest_process_cmdline(pid: i32, bytes: &[u8]) -> Result<(), Error>
Engine::declare_absent_paths(paths: impl IntoIterator<Item = Vec<u8>>) -> Result<(), Error>
```

**「未建模」与「不存在」是两种不同的答案，不得混用：**

- 未声明的路径 → 未建模错误。
- `declare_absent_paths` 声明的路径 → `ENOENT`（内核对不存在名字的答案）。

下表列出 `configure_guest_proc_file` 接受的只读快照路径。

| 前缀 | 可绑定的文件 |
|---|---|
| `/proc/` | `stat`、`uptime`、`loadavg`、`cpuinfo` |
| `/proc/self/` | `maps`、`smaps`、`mountinfo`、`limits`、`statm`、`net/tcp`、`net/tcp6` |
| `/proc/<pid>/` | `cmdline`、`status`、`stat`、`cgroup` |

`configure_guest_process_file(pid, leaf, bytes)` 绑定 `/proc/<pid>/<leaf>`。PID 须为正的 `i32`，路径中使用无前导零的十进制数字。`configure_guest_process_cmdline(pid, bytes)` 是 `leaf` 为 `"cmdline"` 时的简写。调用方提供完整原始字节，包括命令行参数之间和末尾的 NUL。引擎不读取宿主的 `/proc`，也不从应用进程表推导这些文件。`/proc/self/cmdline` 仍从客体参数内存读取。

每次打开时取最新内容，已打开的描述符保留原内容。空文件须显式提供，未配置时按未建模处理，声明不存在与提供内容互斥。绑定单个文件不会生成目录枚举结果。

`launch_apk` 的可选 `proc_self_files` 对象以完整路径为键、客体文件文本为值。JSON 文本中的 NUL 写作 `\u0000`。非 UTF-8 内容通过 Rust 字节接口提供。

### 3.5 对象构造辅助

```rust
Engine::new_string(value: &str) -> Result<u64, Error>
Engine::new_byte_array(bytes: &[u8]) -> Result<u64, Error>
Engine::intern_class(name: &str) -> Result<u64, Error>
```

### 3.6 Application 生命周期（**当前最大的缺口**）

```rust
Engine::resolve_application_class() -> Result<String, Error>
Engine::resolve_app_component_factory_class() -> Result<Option<String>, Error>
Engine::instantiate_manifest_factory() -> Result<u64, Error>
Engine::instantiate_manifest_application(factory: u64, loader: u64) -> Result<u64, Error>
Engine::instantiate_package_application(pkg: u64) -> Result<u64, Error>
Engine::attach_application_context(app: u64, context: u64) -> Result<(), Error>
Engine::publish_primary_application(thread: u64, pkg: u64, context: u64, app: u64) -> Result<(), Error>
Engine::call_application_on_create(app: u64) -> Result<(), Error>

Engine::open_installed_path_class_loader_without_oat(apk, lib_dir, data_dir) -> Result<(u64, u64), Error>
Engine::bind_apk_class_loader(loader: u64, dex: u64) -> Result<(), Error>
Engine::new_detached_activity_thread() -> Result<u64, Error>
Engine::attach_activity_thread(thread: u64) -> Result<(), Error>
Engine::bind_primary_application(thread: u64, loader: u64) -> Result<u64, Error>
Engine::new_detached_primary_package(loader: u64) -> Result<u64, Error>
Engine::new_detached_context(thread: u64, package: u64, override_name: u64) -> Result<u64, Error>
Engine::prepare_main_looper() -> Result<u64, Error>
```

清单的字面量标签写入 `ApplicationInfo.nonLocalizedLabel`，复制时按框架规则去掉首尾空白。资源标签保留 ID。允许备份时，`fullBackupContent` 的 false、true 和资源引用分别对应 -1、0 和资源 ID。禁用备份时该字段为 0。

按 Android 清单默认值，省略 `android:debuggable` 时视为 false。显式可调试应用、自定义 `android:classLoader` 及有歧义的属性不使用默认加载路径。

`Handler()` 使用调用线程已准备的 Looper 与消息队列。尚未准备时抛出包含实际线程名、优先级和线程组的 RuntimeException。 Looper.getThread 返回该 Looper 记录的线程镜像，包括跨线程读取。

HashMap.remove 返回旧值，保留同一桶中其余键的可达性。

String.split 支持 Android 字面分隔符快速路径与 limit 规则。需要正则匹配器时显式停止。

String.trim 只去掉两端不大于 U+0020 的码元，保留未配对代理项和无需裁剪的原引用。

启动示例成对读取刷新率与帧间隔除数，并单独处理消息队列尾部跟踪开关。

SDK 探针验证 DEX 即时与延迟投递后队列状态及回调未提前执行。

postFrameCallback 和延迟版本将操作按到期时间加入动画队列，合并即时帧请求。入队不会自动执行回调或生成显示事件。

启动示例读取可选的 perfetto_sdk_tracing_v2 输入。

消息入队使用客体 Perfetto 开关。关闭 v2 跟踪时分配流标识，缺少开关或要求尚未实现的跟踪时返回错误。

ThreadLocalWorkSource 按客体线程存取 UID，恢复令牌时取低 32 位。

`Message.obtain` 的 8 个公开重载共用消息池，支持空参数、复制消息、指定 Handler、Runnable、what、arg1、arg2 和 obj 的标准组合。复制保留目标、回调、负载和来源 UID，data 使用独立的 Bundle 浅副本。调度时间、标志、队列链接和事件标识不从源消息复制。
新建 Message 分别持有从零开始的 AtomicLong 事件标识。

FrameCallback 接口只声明 doFrame(long)。解析接口不会初始化 Choreographer。

Choreographer 使用客体提供的刷新率、帧间隔除数和时钟建立主线程时间线。开启 VSync 时需要真实接收器，关闭时只建立应用实例。

`initialize_default_instrumentation` 在创建主应用之前初始化默认 Instrumentation，basicInit 绑定 ActivityThread。需要非调试构建和已建立的主包上下文。自定义测试启动器未实现。

主 Looper 上的 `attach_activity_thread` 发布唯一的主线程。`bind_primary_application`
要求该线程和已绑定的单 APK 加载器，返回主包 `LoadedApk`。在工厂运行前先发布
`mBoundApplication` 和包引用。发布后的失败保留已写入的客体状态，拒绝重复绑定。
此入口只处理默认进程，不连接系统的 ActivityManager。

`ActivityManager.MemoryInfo` 与 `RunningAppProcessInfo` 支持空构造和各自的 CREATOR 初始化。直接构造的实例保留构造默认值。

`Engine::configure_running_app_processes(Vec<RunningAppProcess>)` 提供客体可见的有序进程表。调用方自行列出当前进程和可见的其他进程，虚拟机不读取宿主进程。每次调用 `ActivityManager.getRunningAppProcesses()` 都返回独立的 Java 列表和条目。未配置时返回设备配置错误，显式空数组表示观测到空列表。进程名不能为空或含 NUL，PID 必须为正且唯一，UID 必须非负。

`launch_apk` 的客体 JSON 可加入以下字段。示例数字仅用于演示。

```json
{
  "running_app_processes": [
    {"process_name":"example.app","pid":42,"uid":10000,"importance":100},
    {"process_name":"example.app:worker","pid":43,"uid":10000,"importance":300}
  ]
}
```

四项均必填，对应 Java 的 `processName`、`pid`、`uid` 和 `importance`。读取观测条目中未提供的字段会报告字段签名。

`PropertyInvalidatedCache` 按显式客体标志初始化共享内存开关、缓存登记表和处理器表，缺少实际读取的标志时报错。 `Engine::new_current_user_cache` 以给定 QueryHandler 建立当前用户缓存，按标志配置 UID 隔离与统计，登记失效处理器。尚不执行服务查询。
清单未指定应用类时，默认工厂通过框架构造器创建 `android.app.Application`。APK 子类仍执行自身的公开 DEX 构造器。
清单工厂的 `instantiateClassLoader` 和 `instantiateApplication` 按虚方法分派，可继承或调用父类实现。单加载器模式拒绝返回空值或未绑定加载器。

完成上下文挂接后，宿主调用 `publish_primary_application` 校验主线程、包、上下文和应用之间的引用。
首个应用按顺序写入外层上下文、应用列表、包实例、包名缓存和主线程的初始应用字段。重复发布会报错。

`droidvm_apk::application_services` 按清单顺序读取主包的服务声明，展开类名、进程名和继承权限。分别保留应用和服务启用状态、导出规则、前台类型、进程标志、展示属性与带类型的元数据。此接口不执行 Intent 匹配、权限授权或启动调度。

客体 ServiceInfo 继承 ComponentInfo 和 PackageItemInfo 字段，前台服务类型初值为零。 PackageManager.getServiceInfo 支持无标志和 GET_META_DATA，按当前用户解锁状态、组件启用情况筛选。getForegroundServiceType 读取已解析的前台类型位掩码。

清单解析接口 `droidvm_apk::application_providers` 按声明顺序返回 provider、进程、启用状态、初始化顺序和带类型的元数据。字符串、布尔值、整数、浮点位模式与资源 ID 分开存储。另存元数据键的声明顺序，供哈希相同的键在客体 ArrayMap 中排序。它只读取声明，不执行组件。

Provider 的字符串、布尔值、整数和资源 ID 可装入客体 Bundle，浮点值显式报错。BaseBundle.getString 和 getInt 支持带默认参数与不带默认参数的查询。getInt 读取整数和资源 ID，缺失或空值返回默认值，类型不匹配时记录 Bundle 警告并返回默认值。keySet 缓存同一个视图，迭代器分别按 ArrayMap 有符号哈希顺序访问键。

导出状态按目标 SDK 17 的分界处理。读写权限分别继承 provider 和应用的声明，显式空字符串清除继承值。保留直接启动、同步、即时应用可见性和 URI 授权标志。遇到路径权限或嵌套 URI 授权规则时明确报错。

`default_process_providers` 用于单 APK、独占 UID、用户已解锁且无组件覆盖的默认进程。它展开类名并筛选启用的同进程组件，按 initOrder 降序排列。同优先级遵循 Android 16 组件表的逆序遍历，包括哈希碰撞时的顺序。多进程标志不改变启动进程筛选。

`Engine::primary_process_providers` 从已绑定 APK 快照列出默认进程组件。`new_primary_provider_info` 按完整类名查询启用的组件。ProviderInfo 保留 ApplicationInfo 引用、进程名、权限、标签和图标选择，按 GET_META_DATA 决定是否构造元数据 Bundle。缺失或禁用的组件抛出客体 NameNotFoundException。

ProviderInfo 可按 DEX 引用从父类解析 applicationInfo、exported、metaData、packageName 和 name。仅放行已核实的字段签名和继承路径。

`PackageManager.getProviderInfo(ComponentName, int)` 通过来源 ContextImpl 找到已安装包的 ApplicationInfo，按类名和标志生成独立结果。跨包查询超出当前单包范围。

按 authority 调用 `resolveContentProvider(String, int)` 时，在当前用户的已安装主包中查询，支持同一 Provider 的多个名称。仅首个名称保留同步能力。未知名称或不匹配的组件返回 null，跨用户请求和未实现的标志显式报错。

`ProviderInfo.loadXmlMetaData` 通过元数据整数和当前包的 PackageManager.getXml 打开编译 XML。无 Bundle、缺键或值为零时返回 null。捕获资源缺失异常时记录 PackageManager 警告并返回 null。

`Engine::instantiate_package_provider` 使用当前 LoadedApk 的类加载器与 AppComponentFactory，支持 DEX 重写 instantiateProvider 并委托父类。传入完整二进制类名，返回已构造且类型匹配的实例。

`Engine::init_binder_service_cache` 显式向客体 ServiceManager 提供进程级 Binder 缓存。service_manager_get_service 返回匹配的本地引用。未命中时需要 Binder 上下文，不能由 Context 的服务实例缓存替代。 configure_binder_context_object 为当前引擎绑定存活的本地 Binder。未命中缓存时初始化 BinderInternal 的回收观察器并读取显式上下文。

Binder.allowBlocking 对本地 Binder 保留原引用，存在描述符却查不到本地接口时记录客体警告。

ServiceManagerNative 使用客体上下文构造代理，原生后端缺失时不发布服务或保留失败代理。

`Engine::activity_manager_service` 初始化 ActivityManager 的限流缓存和用户缓存，在客体单例锁内查询 activity 服务。查询异常时保留重试机会，未解析接口的 Binder 不作为服务返回。 仅当本地 Binder 的接口描述符匹配且所有者实现 IActivityManager 时缓存该实例，远程代理未实现。

`Engine::is_low_ram_device` 读取设备配置的可选布尔值 configLowRam 和 debugForceLowRam。前者为真时直接判定低内存，后者仅在客体 Build.IS_DEBUGGABLE 为真时生效。缺省属性遵循 Android 的 false 默认值。

客体本地 Binder 支持 attachInterface、queryLocalInterface、getInterfaceDescriptor、pingBinder 和 isBinderAlive。无远程事务或驱动连接。

客体 DEX 可构造 ContentProvider 子类。无参构造初始化用户重定向表、本地 Binder 接口和 Transport，操作码初值为 OP_NONE。附加前 getContext 返回 null，构造过程不发布组件，也不调用 onCreate。

`Engine::attach_provider_info` 分派公开 attachInfo，包括 DEX 覆写和父类调用。框架首次附加时查询客体 appops、读取进程 UID、设置声明权限与 authority 并调用 onCreate。已绑定非空上下文时不重复回调。要求显式配置非调试系统构建，调试日志代理尚未实现。

`call_primary_provider_callbacks` 在主应用发布后、应用 onCreate 前由调用方执行一次。要求主线程和已解锁用户，按 initOrder 依次构造并附加当前进程的组件。返回实例引用，不向系统进程发布。缺少必要输入、需要归因上下文或客体抛出异常时中止后续调用。

示例启动器的配置文件开启 provider_callbacks，并显式指定非调试系统和缺席的 appops 服务槽。关闭该选项可单独验证应用回调。

`Context.getSharedPreferences` 支持单进程 MODE_PRIVATE 的字符串、字符串集合、32 位和 64 位整数、单精度浮点和布尔快照。getString、getStringSet、getInt、getLong、getFloat、getBoolean 只在键缺失时返回默认值，已有键类型不符时抛出客体 ClassCastException。相同包和路径共用实例。显式空目录或已知缺失的文件使用空映射，可写目录优先恢复 .bak 备份，未建模路径、只读目录的待恢复备份及其他值类型均报错。目标 SDK 26 及以上访问凭据加密目录需用 `configure_guest_user_unlocking_or_unlocked` 提供用户状态。

显式可写的偏好目录支持创建独立的 `SharedPreferences.Editor`。putString、putStringSet、putInt、putLong、putFloat、putBoolean、remove、clear 暂存到对应编辑器，返回同一对象。提交前，任何编辑器的改动都不影响已有读取结果。

`putStringSet` 调用时复制精确 HashSet、LinkedHashSet 或 Collections 空集合中的非 null 字符串。传入 null 集合表示删除。读取时返回存储的集合或调用方给定的默认引用，XML 里的重复成员按值去重。

`putLong` 与 getLong 保留全部 64 位有符号整数，偏好 XML 使用十进制 long 元素。

`putFloat` 和 getFloat 保留单精度位模式。比较时区分正负零，所有 NaN 视为相等。XML 支持十进制和特殊值，遇十六进制浮点字面量报错。

`commit()` 先更新同文件共享的内存值，再通过备份替换写入客体 XML。写入失败返回 false，内存变更仍可见。客体可写文件仅在该虚拟机内存中保留。

`apply()` 立即发布内存值，XML 快照按提交顺序排队。调用 `Engine::drain_guest_preference_writes()` 推进客体写入并报告失败。示例启动器在应用回调返回后执行此步。同文件后续的同步提交会等待先前写入。

`android.preference.PreferenceManager` 通过客体上下文取得包名并拼接 `_preferences`。默认偏好文件按 MODE_PRIVATE 打开，两个上下文方法都允许 DEX 覆写。

`setDefaultValues` 两种重载从当前包的编译设置 XML 读取显式默认值。支持 PreferenceScreen、PreferenceCategory 内的 CheckBoxPreference、ListPreference 和 EditTextPreference，批量补齐缺失值并写入独立标记。readAgain 重读也保留已有值。仅建模持久化行为，不创建设置界面。未覆盖的构造器、属性和重复持久化键报错。

`Context.getClassLoader()` 由包装器委托给基类上下文。ContextImpl 优先返回自身指定的加载器，否则返回 LoadedApk 选定的加载器。无包且缺少系统加载器模型时显式失败。
`Context.getApplicationContext()` 通过包装器委托到 ContextImpl。有包时返回该包的应用引用，发布前为 null。仅无包时读取主线程的初始应用。

客体可写目录保留创建时的权限，重复声明已有目录不改变权限。普通 mkdir 默认 0700，stat 与 newfstatat 读取相同元数据。 File.exists、isDirectory 与权限检查读取同一挂载状态，可写目录按所有者权限判断，可写普通文件权限为 0600。

`Context.getCacheDir()` 按客体应用数据目录查找 cache 并复用 File 实例。客体需挂载该目录，缺失时未实现自动创建。

`File.getCanonicalPath()` 可解析根路径 `/`，子路径仍按客体目录边界检查。

启动示例的 `primary_storage_path` 为当前包和 UID 指定客体主卷，可写目录仍需单独配置。

`Collections.emptyList()` 通过已初始化的共享空列表字段返回客体对象。

`Context.getDatabasePath` 按当前 Context 的存储标志取得数据库目录并缓存 File，支持绝对路径和相对名称。在可写挂载范围内按需创建目录，保留已有权限。非法名称、缺失输入和只读挂载分别处理。 `Engine::writable_directory_permissions` 返回可写挂载内已有目录的权限位，普通文件和缺失目录返回 None。

`SQLiteOpenHelper(Context, String, CursorFactory, int)` 构造时校验版本并准备打开参数，不打开数据库。按显式 concurrent_open_helper 标志决定是否按文件名复用锁，示例配置启用。数据库连接与 SQL 执行尚未实现。 getWritableDatabase 依次进入实例锁和打开锁，拒绝递归初始化并解析文件路径。失败时恢复初始化标志，释放锁，不发布数据库。 打开前从 Builder 复制八项参数，引用字段保留对象身份。

`regex::AsciiPattern` 支持 ASCII 字面量、正向字符集、有限转义、串接与贪婪加号。替换使用两行动态规划，未匹配时保留原字符串，拒绝未支持的语法和非 ASCII 输入。

PatternNative 将已编译程序与客体原生分配登记关联，句柄只在所属引擎中有效。

`SQLiteDatabase` 类初始化建立活动数据库弱键表和冲突子句数组，读取客体关闭空闲连接属性。SQLiteClosable 基类构造设置引用计数为 1。 默认数据库错误处理器可独立构造，尚未实现损坏回调。

`SQLiteDatabase.rawQuery(String,String[])` 在首次读取时执行客体 SQL，按框架配置分配 CursorWindow，跨窗口移动时重新取行。游标支持计数、类型转换、边界检查与关闭。

客体类表包含 Cursor、SQLiteQuery、直接游标驱动及相关异常。

SQLite 连接按需生成操作详情，常规记录避免提前格式化参数。

`SQLiteStatement` 复用 `SQLiteProgram` 的准备和绑定逻辑。

升级回调失败后，新建的 helper 重新打开同一文件时读取升级前的版本。

SQLiteDatabase 的 beginTransaction、setTransactionSuccessful、endTransaction 使用当前客体线程的会话。inTransaction 与 isDbLockedByCurrentThread 分别查询事务与连接持有状态。

DEX 的 SQLiteDatabase.execSQL(String) 使用当前会话执行语句。结构变更后推进数据库序号，清理空闲辅助连接，并让借出连接在后续使用时识别过期缓存。

原生执行错误在下一次 step 或 reset 前提取扩展错误码和消息。Java 异常按主码选择类型，保留扩展名和编译 SQL，未实现的客体模式仍显式停止。

客体 SQLite 异常细分约束、只读、忙、完成和存储等类型。中断对应 OperationCanceledException。

显式 BEGIN、COMMIT、END 和 ROLLBACK 与 Java 事务复用会话栈及外层连接，遵循 SQLiteSession.executeSpecial 的命令分类。

双线程测试校验每线程会话、同一数据库池以及仅主 Looper 使用交互标志。

连接池关闭后，正在使用的主连接保持到最后一次归还再关闭。

迁移测试覆盖已有数据库的升级、版本不变与默认降级异常。

SQLiteOpenHelper 按版本选择创建、升级或降级，提交后调用 onOpen 并缓存。嵌套事务共享外层连接，子事务失败使外层回滚。最低版本删除重建和只读转可写仍显式停止。

getVersion 和 setVersion 通过 SQLiteProgram、SQLiteStatement 和线程会话执行 user_version，真实读取列名、列数和受影响行数，完成引用与主连接借还。

每个数据库在每个线程延迟建立 SQLiteSession，复用线程内对象，移除后重新创建，已关闭的数据库不能创建新会话。

关闭池中空闲连接时记录客体 RuntimeException，虚拟机层错误继续向上传播。

SQLiteOpenHelper 调用真实 DEX onConfigure，支持父类分派。Java 异常沿原路径传播并关闭未发布数据库，移除弱表登记，保留关闭原因。

客体 access、faccessat 和 open 按文件所有者权限检查，拒绝写入时不截断文件。修改权限不影响已打开的描述符。

数据库配置失败用例检查原文件权限、初始化标志和未发布状态。

SQLiteOpenHelper 将已打开的文件数据库权限设为 0660。修改失败按 FileUtils 规则写入客体 system 日志，保留目录与日志文件权限。

stat、newfstatat 和 /proc/self/fd 元数据读取客体文件对象当前权限。

客体可写文件权限跟随文件对象，改名和删除不会改变旧描述符引用的权限。

真实 ARM64 用例验证主连接、连接池、数据库关闭守卫和活跃弱键登记，打开失败不发布数据库。

完成本地化后逐项检查自定义标量函数、聚合函数和每连接 SQL，三个集合均为空时返回已配置连接。非空分支显式停止。

连接按 en_US 注册 LOCALIZED 和 PHONEBOOK 主级排序。android_metadata 使用单个 UTF-16 参数，更新语言和重建索引在同一事务内完成。只读与 NO_LOCALIZED_COLLATORS 各按对应分支处理。

虚拟机在未发布连接上中止打开时，遍历该连接残留的原生语句并释放。普通关闭仍保留使用中的语句。

关闭连接时先释放语句缓存并记录关闭操作，成功后清零指针。普通关闭遇到仍在使用的语句会报告忙。

磁盘配置测试组合 SDK 资源表、指定的客体文件系统统计和 ARM64 SQLite 库，核对写入的页大小及日志配置。

实际执行 ARM64 UTF-16 预编译语句并管理语句缓存。按连接类型配置页大小、外键、日志、同步与检查点。无绑定参数的内部查询支持整数和可空字符串。

launch_apk 的 filesystem_statistics 以绝对路径为键，显式提供客体挂载统计。缺省不读取宿主磁盘容量或页大小。

wal_autocheckpoint 可在 DELETE 模式下读写。VFS 拒绝切换 WAL，检查点参数与当前模式不受拒绝影响。

VFS 测试覆盖重复打开、错误日志路径、临时日志和 WAL 文件，并检查失败时不会发布文件方法表。

TRUNCATE 模式在提交后保留零长度日志并允许重用，切回 DELETE 时移除旧日志。

单连接客体 VFS 支持 DELETE 回滚日志、NORMAL 和 FULL 同步。恢复测试使用真实刷出的未提交页和热日志。

fsync 与 fdatasync 检查客体已打开的文件和可写挂载，遵循易失文件系统语义，不保证宿主持久化。

SQLiteConnection 在英语客体中完成 Android SQL 函数注册和 nativeOpen 计时，未实现的跟踪回调或后续配置失败会释放未发布句柄。

可选差分检查使用经 SHA-256 校验的 ICU4J 76.1，验证英语可打印 ASCII 权重和短字符串排序。

Android 电话号码比较、逆序和 UNICODE 排序通过客体 SQL 实际执行。排序限定 en、en-US 的可打印 ASCII，其他字节触发缺失实现错误。

客体 _DELETE_FILE 使用 Android 存储路径前缀和客体环境变量，同名文件在不同引擎中保持隔离。

客体 unlink 仅移除可写挂载中的文件名，已打开描述符继续持有原文件。

strchr 和 strstr 在客体字节串内查找，按 NUL 终止并返回原地址中的偏移。

原生 getenv 与 Java 环境读取共享客体 environ，变量值指针仍指向当前客体内存。

SQLiteConnection.PreparedStatement 的客体对象布局包含 SQL、语句指针、缓存状态及参数元数据。

LinkedHashMap 按 accessOrder 调整命中条目顺序，仅实际重排时增加结构修改计数。

按 Android DatabaseUtils 解析 UTF-16 SQL 前缀、注释和保存点语句，区分内部分类与公开语句类型。

连接池测试以 SDK 资源表校验同步模式与日志设置。

默认页大小按客体 /data 的文件系统统计和系统属性解析，探测失败或结果为零时允许重试。

同步模式区分内存、只读、显式覆盖、兼容 WAL 和普通 WAL，并保留独立日志截断决策。

SQLiteGlobal 读取日志大小、WAL 自动检查点和截断阈值，按各自优先级处理全局设置、资源及系统属性。

无法打开数据库时，SQLiteCantOpenDatabaseException 保存原始原因并通过客体挂载区分目录、缺失路径和已有文件。

nativeOpen 返回或抛出 Java 异常后，按客体时钟结束操作，更新池统计并处理 SQLite 异常清理。虚拟机遇到缺失实现时保留暂停位置。

launch_apk 允许在可选框架资源参数后指定 --sqlite-library PATH SHA256，库大小上限 16 MiB，未传时不自动搜索系统库。

Engine::install_sqlite_library 校验摘要、库名和入口地址。客体连接处理打开标志、lookaside、DQS 和忙超时。

tests/sqlite/build.sh 验证 Android 16 SQLite 源码摘要，分别构建 ARM64 事务探针和连接库。两者复用客体 VFS，无宿主 SQLite 依赖。

SQL 异常的 getMessage 返回原引用，未传消息时返回 null。

SQLException、SQLiteException 与 SQLiteCantOpenDatabaseException 保留继承关系，支持无参及字符串构造。

Choreographer 根据显式属性初始化帧同步开关和线程本地入口。无 Looper 时抛出客体异常。此步骤不投递显示事件。

记录打开操作时采样客体时钟和数据库跟踪开关，准备七个原生参数。

连接构造时立即建立操作日志，随后才复制配置并创建语句缓存。

SQLite 操作日志的数组只建立引用槽，构造事务操作时才初始化日期时间格式器。

DateTimeFormatter 构造预设及已支持模式的不可变指令并绑定 Locale。未接通通用日期时间解析与输出。

ResolverStyle 提供三个枚举实例，DecimalStyle 建立标准符号和独立缓存。

SystemClock 的 uptimeMillis 和 uptimeNanos 在已配置时读取同一个客体单调时钟。

启动示例显式关闭数据库追踪，缺失该字段时保持未配置。

Trace 的数据库标签使用单独的客体开关，不从应用跟踪开关推断。

启动示例支持在原有参数之后追加 --framework-arsc PATH，资源表上限 64 MiB。未提供时不从宿主 SDK 自动读取。

数据库实例先尝试打开主连接池。连接池失败时不登记活动数据库，也不打开数据库关闭守卫。

包含目录分隔符的相对库名在路径校验时失败，重试不会遗留初始化状态。

按低内存判定选择 lookaside 分配，内存数据库保持连接，双引号规则来自 SQLiteDebug。

系统属性的有符号整数解析接受前导 ASCII 空白和十六进制前缀，越界或非法值采用传入默认值。

真实 SDK 表测试校验连接池上限及配置复制后临时标志的处理。

每个连接的预编译语句缓存持有连接引用，并按配置容量初始化 LruCache。 SQLiteConnection 复制配置并准备关闭守卫。连接池打开主连接失败时不发布主连接，也不将池标记为已打开。

连接池构造复制配置并计算连接上限。有限空闲超时需要后台 Looper。

兼容 WAL 设置按逗号分割，识别旧版模式、同步模式和截断大小，重复键采用最后一项，格式错误写入客体日志。

兼容 WAL 未启用时读取其专用同步参数会抛出客体异常。

启动配置的 sqlite_compatibility_wal_flags 为 null 时明确表示系统设置中无该项，省略字段则保持未绑定。

SQLiteCompatibilityWalFlags 读取显式设置快照，区分未配置、缺失和已配置值，读取失败后可重试。

日志模式解析区分只读、内存数据库、显式 WAL 和兼容 WAL。截断标志保留在对应的配置实例。

SQLiteGlobal 按客体系统属性和已安装的框架资源解析日志模式、同步模式、连接池大小和空闲超时。缺表时显式失败。

SQLiteDebug 的延迟初始化类按客体日志级别、UID、构建模式及显式属性记录 SQL 跟踪和双引号规则。

SQLiteDatabase 的实例初始化建立锁、会话供应器和关闭守卫，保留游标工厂和错误处理器。会话按线程延迟创建。

SQLiteConnection 初始化静态空数组，实例按终结器规则登记。

已进入终结器引用链的对象若在内部构造时失败，保留引用链和已写字段并标记失败。

SQLiteDatabaseConfiguration 使用客体默认语言，独立分配集合，并按文件名生成去除邮箱信息的标签。含 @ 的非 ASCII 路径尚未支持。

配置复制重建容器并保留元素引用，不复制截断 WAL 的临时状态。

文件数据库复用原始打开参数，内存数据库从参数副本重建并添加创建标志，空闲超时采用 Builder 默认值。

`File.getCanonicalPath()` 和 `getCanonicalFile()` 在客体挂载目录内规范化路径，可包含尚不存在的尾段。无效路径和超长路径抛出 IOException，越出挂载点或启用规范路径缓存时显式报错。

发布后调用 `call_application_on_create`。默认 Instrumentation 通过虚分派进入客体覆盖方法，支持 `super.onCreate()`。未捕获的客体异常保持 pending。自定义 Instrumentation 尚未实现。

`Application.registerActivityLifecycleCallbacks` 经虚分派在回调列表的监视器内追加引用，保留重复项与 null。`unregisterActivityLifecycleCallbacks` 在同一监视器内按参数的 equals 结果移除首个匹配项。支持 DEX 覆写 equals，比较期间重入修改列表会报错。当前不触发 Activity 事件。

`BroadcastReceiver` 支持子类委托基类构造及抽象 `onReceive` 声明，尚未模拟系统广播投递。
`IntentFilter()` 构造独立的空动作集合，类初始化发布常量、空数组与 Parcelable.Creator。 带字符串的构造器添加首个动作。支持添加、查询和计数动作。插入时驻留动作字符串，按字符串内容去重，四槽与八槽数组在锁内回收。 资源路径集合与动作集合共用 ArraySet 的小数组缓存。

本地接收器分派使用 IIntentReceiver 的 Binder 存根、LoadedApk 内部类和 IntentReceiverLeaked 异常层级，保留登记位置的客体回溯。

`Engine::primary_receiver_dispatcher` 在主包双层 ArrayMap 中按外层上下文和接收器的对象身份登记，使用已绑定的 Instrumentation 和指定或默认 Handler。重复请求复用本地 Binder。仅处理继承 Object 比较方法且每层不超过四个键的情况。

`Context.registerReceiver(receiver, filter)` 对非空接收器完成本地登记后查询 ActivityManager，尚未提交远端登记。空接收器所需的黏性广播缓存查询未实现。

`Engine::intent_filter_actions` 按当前集合的迭代顺序返回独立的 UTF-16 动作快照。

`broadcast::receiver_flags` 对已校验调用方按框架受保护动作、系统包补充声明、兼容性变更和接收器状态计算注册标志。缺少动作保护信息时指出对应索引。此函数不注册接收器。

DEX 可调用 `Intent()` 和 `Intent(String)` 创建空 Intent 或设置已驻留的动作名。
`Intent.putExtra` 支持 String、int、long、boolean、byte[]、String[]、int[]、long[]、boolean[]，返回原 Intent。对应的 getXxxExtra 与 Bundle 的 putXxx/getXxx 使用同一套类型规则。第一次写入创建 Bundle，重复键覆盖原值，缺键返回调用方默认值或 null。
`getExtras()` 无内容容器时返回 null，否则返回 Bundle 浅副本。副本有自己的键值表，数组等引用保留原对象。支持直接构造 `Bundle()`，未实现跨进程 Parcel 或惰性反序列化。

显式 `Intent(Context, Class)` 和 `ComponentName(Context, Class)` 使用上下文的包名与类镜像的二进制名。直接 DEX 构造不启动服务。 ComponentName 也接受包名或上下文与类名字符串，保留原字符串，空引用按重载的检查顺序抛出异常。

`Context.startForegroundService` 仅准备当前用户本地构造且无嵌套数据的 Intent。目标 SDK 21 起拒绝隐式服务。显式组件或限定包的请求设置防重定向检查标志后查询 ActivityManager，尚未提交启动请求。

启动示例可输入进程内存状态并打印服务运行和前台计数。

首次前台服务请求在加入待处理列表后按显式内存压力、亮屏状态更新进程统计，随后仍需 AppOps 启动操作。

启动示例按显式策略输入报告本地待处理服务请求、启动编号和交付次数。

本地服务启动仅在明确的进程、冻结、审查及 AppOps 条件满足时记录待处理请求。登记时交付次数为零，不向应用返回已启动的结果。

本地服务启动先用清单和客体解锁状态解析同包显式组件，再校验用户和进程。只有目标可用时才检查启动策略。

启动示例仅在明确给出 uncached_broadcast_registry 和两组 sticky 数据时安装本地登记服务。

显式安装本地活动管理服务后，按进程和包身份校验本地广播登记。缺少服务、命中 sticky 或超出过滤器支持范围时不返回虚构答复。

受保护广播按客体进程记录接收器快照和 action 索引，登记前检查身份、重复项、容量与 sticky 输入。

重复注册时校验调度器，冲突消息使用客体接收器文本并保留初次注册的 Handler。

通过 Object 的公开方法调用非公开 DEX 类实例时，虚分派保留该类的覆盖实现。

注册重载传递权限、标志和指定的 Handler，保存调度器以便校验后续注册。

Context.startService 向已绑定服务传递后台模式，并区分后台启动限制异常。

前台服务策略拒绝按返回标记构造对应的 Android 异常，可由 DEX 捕获。

IntentFilter.addDataScheme 将不同的 scheme 驻留并按加入顺序去重。

ArrayMap 扩容保留接收器身份，小数组按容量缓存并在回收时清除旧引用。

同包前台服务启动记录调用位置。同名服务更新原记录，哈希冲突的不同服务各自保留。

接收器注册将复用同一上下文与接收器对应的 dispatcher，并校验本地服务答复。

显式绑定的本地 IActivityManager 可接收前台服务启动请求。需要额外系统处理的结果仍显式停止。

**启动序列**（按 `ActivityThread.handleBindApplication` 的顺序）：

```
1. ActivityThread.attach()            -> 发布 sCurrentActivityThread
2. handleBindApplication()
   2.1 解析 manifest 的 application 类名与 AppComponentFactory
   2.2 instantiateClassLoader / instantiateApplication（走真实工厂）
   2.3 Application.attachBaseContext(context)
   2.4 发布主应用与包缓存
   2.5 call_primary_provider_callbacks（本地回调，不向 AMS 发布）
   2.6 Instrumentation.callApplicationOnCreate -> Application.onCreate()
   2.7 静态字段由 onCreate 里的 sput-object 真实发布
3. 后续 Activity / Service / Receiver 生命周期
```

`Application.attach(Context)` 按包私有 final 方法声明，跨包反射调用须在该 Method 上启用访问。调用先虚分派 `attachBaseContext`，成功后沿 `ContextWrapper.mBase` 读取 `ContextImpl.mPackageInfo` 并写入 `mLoadedApk`。反射调用保留 `InvocationTargetException` 和原始异常，宿主入口独立生成诊断。
DEX 可直接调用 `NoSuchMethodException` 与 `NoSuchFieldException` 的无参和 String 构造器。

`attachBaseContext` 可通过 `Class.getDeclaredMethod` 和 `Method.invoke` 读取
`ActivityThread.currentProcessName()`，值来自当前线程绑定的进程记录。

---

### 3.7 客体日期时间

宿主显式绑定时钟、格式化 Locale 和时区。`launch_apk` 配置必须在 `timezone_seconds` 和 `timezone_name` 中选一项。
`Engine::guest_timezone_offset(seconds)` 输入 Unix 秒，返回该时刻向东的偏移秒数。
`TimeZone.getOffset(long)` 使用 Java 毫秒单位。日历和格式器保存自己的时区，后续修改默认时区不改变已创建对象。

`Calendar.getInstance` 支持默认及指定 Locale、TimeZone 的重载。支持字段查询、常用日期时间字段设置、清空、宽松模式、Date 与毫秒互换。
`SimpleDateFormat` 的格式化和解析共用已编译模式、日历及显式的语言数据。`DateFormatSymbols` 返回独立数组。
`NumberFormat.getIntegerInstance` 支持 long、分组开关与整数位数限制。超出实现范围的格式显式失败。

### 3.8 客体安全接口

每个 Engine 独立保存摘要、MAC、加解密和验签状态。通过 `ring` 执行下列已接入算法，未实现的算法或参数显式失败。

| 入口 | 支持范围 |
| --- | --- |
| `MessageDigest` | SHA-256、SHA-384、SHA-512，支持分段输入、取摘要和重置 |
| `Mac` | HmacSHA256，使用显式构造的 SecretKeySpec |
| `Cipher` | AES/GCM/NoPadding 单次加解密，128 或 256 位密钥、96 位 IV、128 位认证标签，可提供附加认证数据。同一引擎拒绝重复使用相同密钥和 IV 加密 |
| `KeyStore` | AndroidKeyStore 只读别名和条目类别。宿主调用 `configure_android_key_store(key_aliases, certificate_aliases)` 后，客体以 `load(null, null)` 初始化。未绑定与显式空集合有区别 |
| `Signature` | Ed25519 验签。宿主通过 `import_ed25519_public_key` 提供 32 字节公钥，客体按 initVerify、update、verify 调用 |

不导入宿主密钥库，不提供私钥签名、硬件证明或证书对象。密钥和 IV 的跨引擎管理由调用方负责。

## 4. 反射

`PathClassLoader.loadClass` 委托引导加载器后，按绑定 APK 的 DEX 顺序查找库类。包名前缀不限制类的定义位置。不为未找到的类创建镜像。

类镜像按 VM 内身份执行 `Object.equals`，包括原始类型与数组镜像。
`Class.getName()` 在镜像上缓存二进制名。类名使用点分隔，数组保留描述符结构，查询不触发目标类初始化。

`Class.isAssignableFrom` 使用与 JNI 相同的类型关系，参数方向按 Java 调用约定处理。查询不触发目标初始化，空参数抛出客体 NullPointerException。

`android.text.InputFilter` 和 `android.text.Spanned` 按接口声明参与解析。抽象方法须由实际接收者实现。

`Class.getDeclaredFields` 和 `getDeclaredConstructors` 返回本类 DEX 声明的新数组，包含非公开成员，查询不初始化目标类。
`getConstructor` 与 `getConstructors` 仅匹配本类 DEX 公开构造器，不继承父类或接口声明。单项查找按参数类型精确匹配，缺失时抛 `NoSuchMethodException`。
`getMethod` 先查公开类方法，再按接口层次查找，方法句柄记录实际声明类。

应用类的 `getDeclaredField` 只查本类，包含非公开声明。每个 Field 的访问标记独立。
`Field.get/set` 共享 DEX 实例与静态字段存储，静态访问触发类初始化并忽略接收者。支持引用、boolean、int、long、double 和已建模的拓宽转换。
非公开字段须先开启访问，final 写入与不支持的装箱类型显式失败。

`Class.getDeclaredMethod` / `getMethod` / `getDeclaredConstructor` / `getField` / `newInstance`，
`Method.invoke` / `setAccessible` / `isAccessible`，`Constructor.newInstance`。
反射实例化时，包私有 DEX 类允许同运行时包调用、已开启访问的句柄或没有 Java 调用者的直接 JNI 调用。跨包无权限时抛 `IllegalAccessException`，抽象类抛 `InstantiationException`，两者均在初始化前检查。
`setAccessible(true)` 允许通过对应反射句柄访问非公开 DEX 构造器，关闭后恢复可见性检查。抽象类和接口始终不可实例化。
`java.lang.Object` 使用独立校验的 Android 16 声明清单查找方法和无参构造器。缺失成员抛 `NoSuchMethodException`，查询成功不自动授予 JNI 方法 ID 或未实现的方法体。
`Class.getSuperclass()` 与 JNI GetSuperclass 共享直接父类查询，不触发初始化。数组返回 Object，接口、Object、基本类型及 void 返回 null。
`Class.newInstance()` 调用 DEX 类可访问的无参构造器，直接传播构造器抛出的异常。缺少无参构造器或类型不可实例化时抛 `InstantiationException`，访问受限时抛 `IllegalAccessException`。
具体 DEX 类的构造器按反射句柄的精确签名执行，参数转换复用 `Method.invoke` 的引用检查和拆箱规则。

约束：

- 解析出的成员必须真实存在于声明类。找不到抛 Java 异常（`NoSuchMethodException` 等），不是 `Err`。
- `Method` 句柄不得到达构造器，`Constructor` 句柄不得到达普通方法。
- 引导类方法按已有声明和精确参数查询，查询不触发类初始化。执行静态方法时初始化声明类，
  复用已有的静态调用实现。无 DEX 的声明不暴露虚构的 dexMethodIndex。
- 引导类单字段反射仅解析 profile 已声明且 Android 16 成员清单允许的签名。
  `profiles/android-36/field-policy.py` 从校验过的官方清单提取字段策略。
  blocked 和超过 target SDK 限制的字段按 NoSuchFieldException 处理，缺少声明或策略时显式报告未建模。
  非公开字段仍需 setAccessible，final 字段拒绝写入。批量枚举仍要求完整元数据。

---

## 5. 错误模型

错误类型必须区分**「未实现」**与**「输入非法」**。下游靠这个判断是缺功能还是用错了。

现有错误变体（新增可以，改语义不行）：

```rust
// 未实现
JavaClassInitializationUnavailable(String)
JavaBytecodeExecutionUnavailable { class, method, descriptor }
JavaLinkingUnavailable(String)
UnsupportedJavaBytecode { class, method, descriptor, pc, opcode }
JavaInvocationUnavailable { caller, pc, class, method, descriptor }
UnsupportedJni(u32)
UnsupportedJvm(u32)
UnsupportedImport(String)
UnsupportedSyscall { number, location }
JavaDateEnvironmentUnavailable(String)
MissingFilesystemStatistics(String)

// 输入非法
InvalidJavaMethod(String)
InvalidJavaObject(String)
InvalidJavaField(String)
InvalidJavaArray(String)
InvalidJavaString(String)
InvalidJavaType(String)
InvalidJavaBytecode { class, method, descriptor, pc, reason }
JavaFieldUnavailable { class, name, descriptor, is_static }
JavaMethodUnavailable { class, name, descriptor, is_static }
NativeBindingUnavailable { class, method, descriptor, is_static }

// 客体异常
UncaughtJavaException { object: u64 }
JavaExceptionReport { object: u64, summary: String, trace: String, source: Box<Error> }
```

---

## 6. 验证方式

### 6.1 差分对照（首选）

本机真实 JDK 生成期望值，硬编码进 Rust 测试。**不引入 `jni` crate，不动生产代码。**

已用这个方式验证过 `Random` / `StringBuilder.reverse` / `ConcurrentHashMap` / `Base64`，
全部零 bug。

### 6.2 AOSP 源码

每一条语义都要能指到 AOSP 的具体文件和行号，写在注释里。
没有出处就说明没查清，不要实现。

`tests/sqlite/build.sh` 校验 Android 16 的 SQLite 源码并编译 ARM64 数据库测试库。单独执行 `cargo test --locked -p droidvm-emu --test sqlite -- --ignored` 验证提交、回滚、聚合与客体时钟。此测试独立于 Java 数据库连接。 同时校验客体可写文件的只读重开和文件头。使用单连接、内存日志和关闭同步的易失挂载，未实现持久化保证。

### 6.3 验收标准

**对一组真实第三方 APK，`Application.onCreate` 完整执行并返回。**

测试素材：自建小 APK（覆盖各种 `Application` 子类形态：直接继承、
带 `AppComponentFactory`、带 `androidx.startup` Initializer、带静态初始化块）+
公开 AOSP 源码。

字符串样式以 UTF-16 单元计数。AAPT2 可在任意合法边界写入空区间，解析后仍保留样式标记，禁止按纯文本读取。

资源类型可保留没有任何配置值的 ID 空位。按原 ID 查询，空位保持无值，不重排其后的条目。清单引用的本地资源必须有实际条目和匹配的类型。

AAPT2 生成的零包资源表只有空全局字符串池。清单包名匹配且没有本地资源引用时，可读取应用元数据。需要实际资源目录的调用仍须失败。

内部 WeakHashMap 在首次回收前按非空键的对象身份更新已有条目，替换值保留原链和修改计数。 插入超出阈值时扩容并依照保存的散列重新链接，保留弱引用和队列。

ResourcesImpl 初始化主题原生分配注册表。小额 malloc 分配只累计通知次数，不增加非 malloc 字节数。第 64 次通知需要 ART 内存压力检查时显式中止。

`Engine::new_resource_theme` 创建 Theme、ThemeImpl 和 ThemeKey，登记清理回调与弱引用，并持有原静态资源管理器。失败时回滚登记。自动回收和主题重新绑定尚未实现。

`apply_initial_resource_style` 只支持为新主题首次强制应用样式。`resolve_resource_attribute` 在原资源管理器中查询，按参数决定是否跟踪资源引用。未找到时返回 false 并保留输出。

`Context.getTheme()` 在主题锁内缓存首次创建的主题，未选定资源时按目标 SDK 选择系统样式。`Resources.Theme.resolveAttribute` 可从 DEX 和 JNI 写入 TypedValue。

`Engine::adjusted_default_locale_list` 从客体系统属性建立默认语言列表，独立于格式化语言。支持单个内建语言标签。register_minikin_locale_list 在当前虚拟机按补全后的语言、文字和地区分配 ID，空列表对应零。

`Color.pack(int)` 将 sRGB 的 ARGB 位模式写入颜色长整数的高 32 位。类初始化装入命名颜色。

`Paint` 和 `TextPaint` 的静态形状包含 Style、Cap、Join、Align 枚举及独立查找数组。静态初始化只建立锁和语言缓存，不初始化原生分配注册表。

空构造与标志构造在客体中登记独立的 Paint 句柄，保存标志、语言、默认字体变体选择和字号。按绑定包目标 SDK 判定兼容性变更 279646685，未配置覆盖。构造失败释放已登记的状态。字号初值为 12，忽略负值和 NaN。只支持对象状态，不执行字体测量和绘图。

`StaticAssets::style` 从已选配置的静态样式读取父链，子项覆盖继承值，并保留定义样式、所属资源表和配置标志。支持主题属性别名。缺失父样式时返回空，动态包映射暂未实现。

`AssetConfig` 区分未提供 uiMode 与显式零值。静态样式支持按界面类型和夜间模式筛选，`resolve_attribute` 跟踪属性指向的资源并合并配置标志。

`Directory::read_xml` 按单包的密度、SDK 和语言配置解析 xml 资源。读取同一 APK 内的编译 XML，返回元素深度、属性命名空间、资源 ID、编译类型与值。仅接受无命名空间的元素和无正文的树结构，拒绝越界、闭合错误及未知节点。`read_xml_document` 额外保留原始字符串池和各元素的名称索引。

`Resources.getXml(int)` 为已绑定 APK 的编译 XML 开启独立游标。按资源文件与 cookie 缓存 XmlBlock，解析器和缓存各持有引用。支持 next、getEventType、getDepth、getName、按命名空间和名称读取字符串属性以及 close。框架 XML、正文和非字符串属性转换未实现。 临时 TypedValue 在读取失败后归还。无效资源 ID、非字符串类型与缺少文件分别生成客体 NotFoundException，文件缺失时保留 FileNotFoundException 原因。

`Context.getString(int)` 通过虚调用依次取得 Resources 和字符串。`Resources.getString(int)` 通过当前 Resources 实例的资源表、密度和语言返回普通字符串，资源缺失抛出客体 Resources.NotFoundException。格式化重载、富文本与非字符串强制转换尚未实现。

在仓库根目录依次执行 `tests/apks/check-sdk36.sh` 和 `tests/apks/build.sh`，随后执行 `cargo test --locked -p droidvm-emu --test lifecycle -- --ignored`。测试比较挂接后与 onCreate 返回后的静态字段，要求由 DEX 发布反射取得的进程名。

**不设置「覆盖率」指标。** 覆盖率会诱导为了数字而放宽容错。
以「真实 APK 能跑通到哪一步、卡点原文是什么」为交付物。

---

## 7. 提交纪律

- 一小步一提交。格式与严格 Clippy（`-D warnings`）必须通过。
- 每个改变行为的提交同时更新本文件。
- 提交信息说明**为什么**，不是改了什么。
- 不提交诊断打印代码（`eprintln!` 之类）。要诊断就临时加、用完删。

---

## 8. 已知缺口清单

按下游实际卡到的顺序：

| 缺口 | 说明 |
| --- | --- |
| **Application 生命周期** | §3.6。已验证多个第三方 APK 的默认和自定义 onCreate。已支持本地 Provider 回调，系统发布及更多应用依赖仍待实现 |
| 引导类反射 | 未支持的实例方法、构造器及无实现的静态方法仍显式失败 |
| 日期和数字格式 | 支持内置 Locale 的日期符号和整数格式化。未覆盖任意 Locale、货币及小数格式 |
| 日历和时区 | 支持 1583 年起的公历日期和命名时区。按周、纪元、偏移量等字段设置时间仍有限制 |
| `SimpleDateFormat` | 支持常用日期、时间、毫秒和数字偏移模式。未覆盖文本时区名和周日期模式 |
| `DateFormat` 样式工厂 | 未声明也未实现 |
| 非空路径的 `struct stat` 输出 | 已支持已建模路径的类型、权限和大小，缺失的元数据仍待补齐 |
| 进程工作目录、设备路径、持久化 | 未实现 |
| 弱引用、GC、volatile 同步 | 已有弱引用登记、弱键表和部分 volatile 字段操作，未实现垃圾回收和完整的 Java 内存模型 |
| 通用虚方法与接口派发 | 部分未实现 |
