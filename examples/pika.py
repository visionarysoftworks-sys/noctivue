import pandas as pd
from openpyxl import load_workbook
from openpyxl.styles import Font, PatternFill, Border, Side, Alignment
from openpyxl.utils import get_column_letter
from openpyxl.worksheet.table import Table, TableStyleInfo
from openpyxl.formatting.rule import ColorScaleRule
from openpyxl.worksheet.datavalidation import DataValidation
from pathlib import Path
import re, os, json, textwrap

domains = {
"Core Types, Errors & Diagnostics": """
Option|Result|Either|Maybe|Outcome|ErrorContext|ErrorChain|ErrorCatalog|ErrorCodes|DiagnosticEngine|SourceSpan|SourceMap|Backtrace|StackTrace|PanicHooks|Assertions|Contracts|InvariantChecks|ValidationCore|TypeNames|TypeIntrospection|StableHash|Identity|Version|FeatureFlags|Capabilities|ResourceHandle|ScopeGuard|DeferredAction|CancellationToken|ExitStatus|ProcessStatus|ByteOrder|PlatformInfo|BuildInfo
""",
"Collections & Data Structures": """
ArrayList|Deque|RingBuffer|LinkedList|HashMap|HashSet|OrderedMap|OrderedSet|BTreeMap|BTreeSet|MultiMap|BiMap|PriorityQueue|BinaryHeap| FibonacciHeap|Trie|RadixTree|PrefixIndex|IntervalTree|RTree|BTree|BPlusTree|SkipList|BloomFilter|CuckooFilter|HyperLogLog|LRUCache|LFUCache|ARC_Cache|ConcurrentMap|ConcurrentSet|SmallVector|BitSet|SparseSet|GraphCollections|DisjointSet
""",
"Algorithms & Iteration": """
Sorting|Searching|SelectionAlgorithms|GraphAlgorithms|ShortestPaths|MinimumSpanningTree|FlowAlgorithms|StringMatching|PatternSearch|CompressionAlgorithms|Checksums|HashAlgorithms|EncodingAlgorithms|ParsingCombinators|Iterators|LazySequences|ParallelIterators|StreamProcessing|WindowFunctions|SamplingAlgorithms|RandomizedAlgorithms|ApproximationAlgorithms|DynamicProgramming|GeometryAlgorithms|SchedulingAlgorithms|RateLimitingAlgorithms|RetryAlgorithms|DiffAlgorithms|PatchAlgorithms|MergeAlgorithms|TextDiff|TopologicalSort|UnionFindAlgorithms|NumericAlgorithms|AlgorithmBenchmarks
""",
"Text, Unicode & Internationalization": """
Utf8|UnicodeProperties|UnicodeNormalization|GraphemeSegmentation|WordSegmentation|LineBreaking|TextWidth|CaseMapping|Locale|LanguageTags|CLDRData|Collation|PluralRules|MessageFormatting|TranslationCatalog|IcuMessageFormat|DateLocalization|NumberLocalization|CurrencyFormatting|PhoneNumberParsing|AddressFormatting|Transliteration|BidirectionalText|TerminalText|AnsiStyling|Regex|RegexUnicode|GlobPatterns|TextTemplates|Markdown|CommonMark|HtmlEntities|MojibakeDetection|TextSearch|Spellchecking|Tokenizer
""",
"Math, Numerics & Scientific Computing": """
BigInteger|BigDecimal|Rational|ComplexNumbers|Intervals|UnitsOfMeasure|DimensionalAnalysis|LinearAlgebra|Matrix|VectorMath|Quaternion|DualNumbers|AutomaticDifferentiation|Statistics|DescriptiveStatistics|Probability|Distributions|RandomSampling|NumericalIntegration|NumericalDifferentiation|RootFinding|Optimization|LinearProgramming|NonlinearOptimization|FFT|SignalProcessing|Interpolation|SplineCurves|Geometry2D|Geometry3D|ComputationalGeometry|NumericalSolvers|SparseMatrices|ScientificArrays|NumericalStability|SIMDMath
""",
"Time, Scheduling & Localization": """
Clock|MonotonicClock|Duration|Instant|Date|TimeOfDay|DateTime|TimeZones|CalendarSystems|BusinessCalendars|CronExpressions|ScheduleEngine|Timers|Stopwatch|Deadline|Timeouts|LeapSeconds|TimestampParsing|Rfc3339|Rfc2822|HumanizedTime|DateRanges|RecurrenceRules|WorkdayCalculator|LocaleNegotiation|TimezoneDatabase|ClockInjection|TimeMocking|TemporalIntervals|EventTime|LogicalClocks|HybridLogicalClock|NtpClient|PtpSupport|TimeSeries
""",
"Filesystem, Storage & Data Access": """
Path|PathGlob|DirectoryWalker|FileWatcher|AtomicFile|TemporaryFiles|FileLocks|Permissions|FilesystemMetadata|FileIdentity|SymbolicLinks|MemoryMappedFiles|VirtualFilesystem|ArchiveTar|ArchiveZip|Archive7z|CompressionGzip|CompressionZstd|CompressionLz4|CompressionBrotli|FileTypeDetection|MimeTypes|DiskUsage|DirectorySize|StorageQuota|ContentAddressedStorage|BlobStore|KeyValueStore|AppendOnlyLog|WriteAheadLog|LocalCache|CacheEviction|FileDeduplication|FileIntegrity|FilesystemEvents|SecureTempStorage
""",
"Serialization, Schemas & Data Formats": """
Json|JsonStreaming|JsonSchema|JsonCanonicalization|Xml|XPath|XQuery|Yaml|Toml|Csv|Tsv|Ini|PropertiesFormat|MessagePack|Cbor|Bson|Avro|ProtocolBuffers|FlatBuffers|CapnProto|Thrift|Parquet|ArrowIpc|OrcFormat|Hdf5|Netcdf|Asn1|DerEncoding|PemEncoding|BinaryReader|BinaryWriter|SchemaRegistry|SchemaEvolution|DataValidation|DataMigrations|FormatNegotiation
""",
"Networking & Internet Protocols": """
Tcp|Udp|UnixSockets|Tls|Dtls|Quic|HttpCore|Http1|Http2|Http3|HttpClient|HttpServer|WebSocket|WebTransport|DnsResolver|DnsServer|DhcpClient|Smtp|Imap|Pop3|FtpClient|SftpClient|Ssh|Mqtt|Amqp|NatsProtocol|Grpc|ThriftRpc|IpAddress|Cidr|ProxyProtocol|SocksProxy|NetworkInterfaces|PacketCapture|SocketDiagnostics|NetworkSimulator
""",
"Web, APIs & Backend Frameworks": """
Routing|Middleware|RestServer|RestClient|OpenApi|ApiVersioning|GraphQL|GraphQLClient|Webhooks|Cors|CookieJar|SessionManagement|AuthenticationWeb|AuthorizationWeb|OAuth2|OpenIdConnect|Saml|RateLimitMiddleware|RequestValidation|ResponseCompression|StaticFiles|TemplateEngine|ServerSentEvents|WebSocketGateway|ReverseProxy|ApiGateway|BackgroundJobs|TaskQueue|HealthChecks|ReadinessChecks|GracefulShutdown|MultipartForms|FileUploads|ContentSecurityPolicy|WebSecurityHeaders
""",
"Databases, Querying & Data Systems": """
SqlCore|SqliteDriver|PostgresDriver|MysqlDriver|MariaDbDriver|SqlServerDriver|OracleDriver|OdbcBridge|DatabasePool|Transactions|QueryBuilder|TypedSql|MigrationEngine|OrmCore|EntityMapping|ActiveRecord|RepositoryPattern|RedisClient|MongoClient|CassandraClient|ScyllaClient|DuckDbDriver|ClickHouseClient|ElasticsearchClient|OpenSearchClient|VectorDatabaseClient|DatabaseIntrospection|ChangeDataCapture|DatabaseReplication|DistributedTransactions|ConnectionHealth|QueryTracing|QueryPlanInspector|DatabaseTesting|DataFixtures
""",
"Security, Cryptography & Identity": """
SecureRandom|EntropySources|Hashing|Sha256|Sha3|Blake3|Hmac|AesGcm|ChaCha20Poly1305|Ed25519|X25519|Rsa|Ecdsa|KeyDerivation|Argon2|Scrypt|PasswordHashing|SecretStore|KeyManagement|CertificateParsing|CertificateValidation|TlsIdentity|Jwt|Paseto|Macaroons|Totp|WebAuthn|Passkeys|SecureCookies|ConstantTime|ZeroizeMemory|SecurityPolicy|SandboxPolicy|PermissionModel|AuditEvents|CryptoAgility
""",
"Concurrency, Async & Parallelism": """
AsyncCore|Future|TaskRuntime|Executor|WorkStealing|StructuredConcurrency|Cancellation|AsyncChannels|MpscChannels|MpmcChannels|SelectOperations|Mutex|RwLock|Semaphore|Barrier|ConditionVariable|AtomicOperations|LockFreeQueue|LockFreeStack|ThreadPool|ScopedThreads|ParallelLoops|ParallelCollections|ActorRuntime|AsyncStreams|Backpressure|RateControl|DeadlockDetection|RaceDetection|TaskTracing|AsyncFileIo|AsyncNetworking|CpuAffinity|ThreadNaming|CooperativeScheduling|DistributedLocks
""",
"Operating Systems, Processes & FFI": """
Environment|CommandLine|ProcessSpawn|ProcessSignals|ProcessSupervision|ExitCodes|Pipes|PseudoTerminals|TerminalControl|TerminalInput|TerminalOutput|SystemInfo|CpuInfo|MemoryInfo|OsRelease|UserAccounts|GroupsAndUsers|PermissionsOs|FileDescriptors|WindowsHandles|DynamicLibraries|ForeignFunctionInterface|CAbi|CppInterop|RustInterop|CallingConventions|StructLayout|MemoryProtection|VirtualMemory|SystemServices|ServiceManager|RegistryAccess|WindowsApi|PosixApi|LinuxSyscalls|CrashReporting
""",
"GUI, Desktop & Application UI": """
GuiCore|WindowManagement|WidgetCore|Button|TextInput|TextArea|Labels|Menus|Toolbars|Dialogs|FileDialogs|Notifications|LayoutFlex|LayoutGrid|LayoutConstraints|LayoutDocking|ThemeEngine|StyleSheets|Typography|IconSystem|EventRouting|FocusManagement|AccessibilityTree|Clipboard|DragAndDrop|InputMethods|TouchGestures|DataBinding|ReactiveState|VirtualizedLists|TablesAndGrids|ChartsWidgets|RichTextEditor|CodeEditorWidget|GuiTesting
""",
"Graphics, Imaging, Audio & Video": """
Canvas2D|VectorGraphics|SvgRenderer|RasterImages|PngCodec|JpegCodec|WebpCodec|AvifCodec|ImageTransforms|ImageFilters|ColorManagement|FontRasterization|TextShaping|OpenGl|Vulkan|Direct3D|MetalBridge|GpuAbstraction|ShaderCompiler|ShaderGraph|TextureManagement|MeshProcessing|SceneGraph|AnimationTimeline|AudioCore|AudioCapture|AudioPlayback|AudioCodecs|Midi|VideoDecode|VideoEncode|VideoPlayback|StreamingMedia|CameraCapture|ScreenCapture|MediaMetadata
""",
"Testing, Quality & Verification": """
UnitTesting|IntegrationTesting|SystemTesting|PropertyTesting|FuzzTesting|Coverage|MutationTesting|SnapshotTesting|GoldenTesting|BenchmarkHarness|Mocking|TestDoubles|AssertionsTesting|TestFixtures|TestDiscovery|ParallelTestRunner|TestFiltering|TestRetries|TestIsolation|VirtualClockTesting|NetworkMocking|HttpTestServer|DatabaseTestHarness|GuiAutomation|AccessibilityTesting|ContractTesting|ApiTesting|LoadTesting|StressTesting|ChaosTesting|DeterministicTesting|DifferentialTesting|CompilerConformance|StaticAnalysis|FormalContracts
""",
"Observability, Diagnostics & Performance": """
StructuredLogging|LogFormatting|LogFiltering|LogRotation|Tracing|DistributedTracing|Metrics|MetricsExport|OpenTelemetry|PrometheusExporter|HealthTelemetry|CrashDumps|Symbolication|StackSampling|CpuProfiler|HeapProfiler|AllocationProfiler|FlameGraphs|LatencyHistograms|PerformanceCounters|EventTracing|AuditLogging|DiagnosticBundles|RuntimeIntrospection|MemoryLeakDetection|ResourceTracking|SlowQueryDetection|RequestCorrelation|TraceContext|TelemetryRedaction|PrivacyFiltering|SloCalculations|AlertRules|ProfilingAnnotations|BenchmarkReports
""",
"Cloud, Distributed Systems & Deployment": """
CloudCore|AwsSdkCore|AzureSdkCore|GoogleCloudCore|ObjectStorage|CloudQueues|CloudPubSub|CloudSecrets|CloudIdentity|CloudFunctions|ContainerImages|ContainerRuntimeClient|KubernetesClient|KubernetesOperators|ServiceDiscovery|ConfigurationClient|DistributedConfig|DistributedCache|DistributedLocks|LeaderElection|ConsensusRaft|DistributedScheduler|WorkflowEngine|SagaOrchestration|EventBus|EventSourcing|Cqrs|ResiliencePatterns|CircuitBreaker|Bulkhead|RetryPolicies|ServiceMeshTelemetry|DeploymentManifests|InfrastructureAsCode|ArtifactAttestation|SbomGenerator
""",
"Developer Tools, Build & Package Ecosystem": """
CliArguments|CliPrompts|CliTables|CliProgress|TerminalUi|ShellCompletion|ProjectTemplates|WorkspaceManager|BuildGraph|BuildCache|RemoteBuildCache|IncrementalBuild|BuildReproducibility|CrossCompilation|LinkerDriver|ArtifactPackaging|InstallerBuilder|UpdateManager|PackageResolver|PackagePublishing|RegistryClient|RegistryServer|DependencyGraph|LicenseScanner|VulnerabilityScanner|SbomReader|PackageSigning|BuildProvenance|CodeFormatter|CodeLinter|LanguageServerProtocol|RefactoringEngine|ApiDocGenerator|DocSiteGenerator|SourceIndexer|CodeSearch
""",
"Embedded, Hardware & Edge Computing": """
EmbeddedCore|NoStdSupport|BareMetalStartup|InterruptController|Dma|Mmio|Gpio|I2c|Spi|Uart|CanBus|Pwm|Adc|Dac|UsbHost|UsbDevice|BluetoothLe|WifiProvisioning|EthernetPhy|FlashStorage|Eeprom|Watchdog|PowerManagement|SensorAbstraction|RtosBindings|RtosScheduler|BootloaderSupport|FirmwareUpdate|SecureBoot|HardwareRandom|BoardSupportPackages|DeviceTree|JtagDebug|Semihosting|EdgeTelemetry|IndustrialProtocols
""",
"AI, Machine Learning & Data Engineering": """
TensorCore|TensorArrays|AutodiffEngine|ModelInference|OnnxRuntimeBridge|ModelFormat|ModelQuantization|CpuInference|GpuInference|EmbeddingModels|VectorSearch|NearestNeighbors|FeatureEngineering|DataFrames|ColumnarData|DataPipelines|BatchProcessing|StreamingAnalytics|CsvAnalytics|ParquetAnalytics|StatisticsModels|LinearRegression|ClassificationModels|Clustering|TimeSeriesForecasting|TokenizationNlp|TextEmbeddings|ImageInference|ModelServing|InferenceScheduling|DatasetVersioning|ExperimentTracking|ModelMetrics|PrivacyPreservingMl|MlInterop
"""
}

# Normalize and validate exactly 20 groups x 35 entries.
clean_domains = {}
for domain, raw in domains.items():
    names = [x.strip() for x in raw.replace("\n", "").split("|") if x.strip()]
    # Remove accidental leading spaces and duplicates while preserving order.
    names = list(dict.fromkeys([re.sub(r"\s+", "", x) for x in names]))
    if len(names) != 35:
        print(domain, len(names), names)
    clean_domains[domain] = names

all_names = [(d, n) for d, ns in clean_domains.items() for n in ns]
assert len(clean_domains) == 20
assert len(all_names) == 700
assert len({n.lower() for _, n in all_names}) == 700

domain_details = {
"Core Types, Errors & Diagnostics": ("Foundational", "Provide stable, allocation-conscious primitives and consistent error/diagnostic behavior used across the ecosystem.", "Prefer small, composable APIs; define error semantics and source-location support consistently."),
"Collections & Data Structures": ("Foundational / Extended", "Provide well-specified containers and indexes with documented complexity, memory behavior, iteration guarantees and concurrency characteristics.", "Benchmark realistic workloads; document ordering, hashing, invalidation and worst-case behavior."),
"Algorithms & Iteration": ("Extended", "Offer reusable, tested algorithms and lazy/parallel iteration facilities without forcing application developers to reimplement common operations.", "Specify complexity, stability, determinism and allocation behavior; include adversarial tests."),
"Text, Unicode & Internationalization": ("Foundational / Extended", "Handle real-world text correctly across Unicode, locales, search, formatting and terminal environments.", "Use current Unicode/CLDR data; distinguish bytes, code points, graphemes and display width."),
"Math, Numerics & Scientific Computing": ("Extended", "Provide reliable numerical primitives, scientific algorithms and explicit precision/overflow behavior.", "Document numerical error bounds, precision, conditioning and SIMD fallbacks."),
"Time, Scheduling & Localization": ("Foundational / Extended", "Make timestamps, time zones, recurrence, deadlines and localized formatting predictable and testable.", "Inject clocks in tests; distinguish wall clocks from monotonic clocks; track timezone data versions."),
"Filesystem, Storage & Data Access": ("Foundational / Extended", "Provide safe filesystem operations, streaming storage, archives, caches and integrity primitives across platforms.", "Define atomicity and symlink behavior; test permissions, races, large files and crash recovery."),
"Serialization, Schemas & Data Formats": ("Extended", "Support interoperable formats, streaming codecs, schema validation and safe schema evolution.", "Set resource limits; reject ambiguous input; test canonicalization and compatibility."),
"Networking & Internet Protocols": ("Extended", "Provide interoperable protocol clients, servers and low-level networking building blocks.", "Require timeouts, cancellation, bounded buffers, TLS policy and protocol conformance tests."),
"Web, APIs & Backend Frameworks": ("Extended", "Make secure API and web-service development consistent, observable and easy to deploy.", "Secure defaults, request limits, explicit auth boundaries, graceful shutdown and integration tests."),
"Databases, Querying & Data Systems": ("Extended", "Provide reliable database connectivity, typed querying, migrations, pooling and operational diagnostics.", "Test transactions, cancellation, pool saturation, migrations and driver-specific semantics."),
"Security, Cryptography & Identity": ("Foundational / Extended", "Provide vetted cryptographic primitives, identity protocols, secret handling and policy enforcement.", "Do not invent cryptography; use reviewed implementations, known-answer tests and security review."),
"Concurrency, Async & Parallelism": ("Foundational / Extended", "Offer composable concurrency primitives with cancellation, backpressure, observability and predictable shutdown.", "Specify fairness and memory ordering; test races, cancellation and deadlocks."),
"Operating Systems, Processes & FFI": ("Foundational / Extended", "Provide consistent OS abstractions and safe boundaries for native libraries and process management.", "Isolate unsafe/native code; test ABI layouts and behavior on each supported OS."),
"GUI, Desktop & Application UI": ("Extended / Flagship", "Provide a cohesive cross-platform GUI system with widgets, layout, accessibility, input and reactive state.", "Test keyboard-only access, screen readers, DPI, localization, rendering consistency and platform integration."),
"Graphics, Imaging, Audio & Video": ("Extended", "Provide media codecs, GPU abstractions, image/audio/video pipelines and graphics primitives.", "Respect codec licensing; test color correctness, resource lifetimes and hardware fallback paths."),
"Testing, Quality & Verification": ("Foundational / Extended", "Make correctness, regression prevention, fuzzing and deterministic testing accessible by default.", "Ensure reproducibility, minimized failing cases, stable test isolation and machine-readable reports."),
"Observability, Diagnostics & Performance": ("Foundational / Extended", "Give applications consistent logging, tracing, metrics, profiling and privacy-aware diagnostics.", "Bound overhead and cardinality; redact secrets; support export formats and disabled-mode cost tests."),
"Cloud, Distributed Systems & Deployment": ("Extended", "Provide composable cloud integrations and distributed-system patterns with reliability and provenance built in.", "Avoid vendor lock-in; test retries, idempotency, consistency, failure recovery and secret handling."),
"Developer Tools, Build & Package Ecosystem": ("Foundational / Extended", "Make the SDK reproducible, discoverable, secure, fast and pleasant to use from CLI and IDEs.", "Sign artifacts, produce provenance/SBOMs, preserve lockfile determinism and test offline workflows."),
"Embedded, Hardware & Edge Computing": ("Extended / Specialized", "Support constrained targets, peripherals, firmware lifecycle and deterministic hardware access.", "Keep no-std/minimal-runtime options; test on real boards and document timing/power assumptions."),
"AI, Machine Learning & Data Engineering": ("Extended / Specialized", "Enable data preparation, model interoperability and inference without making the language dependent on one ML vendor.", "Define tensor layouts, numeric precision, model provenance, resource limits and CPU fallback.")
}

purpose_map = {
"Option":"Represent a value that may be absent without sentinel values.",
"Result":"Represent success or failure with explicit, composable error propagation.",
"Either":"Represent a value that can be one of two typed alternatives.",
"Maybe":"Provide optional-value operations and safe defaulting helpers.",
"Outcome":"Represent operation completion states including cancellation and partial success.",
"ErrorContext":"Attach structured context and causal information to failures.",
"ErrorChain":"Preserve nested causes while rendering concise user-facing errors.",
"DiagnosticEngine":"Create structured compiler and runtime diagnostics with source spans and fix suggestions.",
"SourceSpan":"Represent byte/token ranges in source files consistently.",
"Backtrace":"Capture and symbolize call stacks for debugging and crash reports.",
"Regex":"Compile and execute regular expressions with explicit resource limits.",
"UnicodeNormalization":"Normalize text using Unicode normalization forms.",
"TimeZones":"Convert civil times using versioned IANA timezone data.",
"ClockInjection":"Allow production code to receive clocks and tests to supply deterministic clocks.",
"AtomicFile":"Write files using safe temporary-file and atomic-replacement patterns.",
"FileWatcher":"Observe filesystem changes with normalized cross-platform event semantics.",
"ContentAddressedStorage":"Store immutable content by cryptographic digest and deduplicate identical objects.",
"WriteAheadLog":"Persist ordered changes so storage can recover after crashes.",
"JsonStreaming":"Parse and emit large JSON documents incrementally with bounded memory.",
"SchemaEvolution":"Check compatibility between schema versions and generate migration guidance.",
"Http3":"Implement HTTP semantics over QUIC with cancellation, flow control and diagnostics.",
"Tls":"Provide secure TLS client/server configuration with certificate validation and modern defaults.",
"WebSocket":"Support full-duplex web communication with backpressure and heartbeat handling.",
"OpenApi":"Generate, validate and consume OpenAPI descriptions for typed APIs.",
"RateLimitMiddleware":"Apply configurable per-identity and global request limits with observable rejection behavior.",
"DatabasePool":"Manage bounded database connections with health checks, timeouts and graceful draining.",
"TypedSql":"Validate SQL query parameters and result shapes against declared schemas where feasible.",
"MigrationEngine":"Apply versioned database migrations with locking, rollback policy and audit history.",
"Argon2":"Provide password hashing through vetted Argon2id implementations and safe parameter defaults.",
"WebAuthn":"Implement passkey registration and authentication flows with origin and challenge validation.",
"SecretStore":"Retrieve, rotate and redact secrets through pluggable secure providers.",
"StructuredConcurrency":"Ensure child tasks have explicit lifetimes, cancellation and error propagation.",
"Backpressure":"Prevent producers from overwhelming consumers through bounded flow control.",
"DeadlockDetection":"Offer optional diagnostics for lock-order cycles and stalled task graphs.",
"ForeignFunctionInterface":"Define safe wrappers and ownership rules for calls across language boundaries.",
"MemoryMappedFiles":"Map files into address space with explicit lifetime, alignment and flush semantics.",
"AccessibilityTree":"Expose UI semantics and navigation to assistive technologies.",
"ReactiveState":"Propagate state changes to dependent UI elements with predictable scheduling.",
"VirtualizedLists":"Render large lists by recycling visible rows rather than creating every item.",
"GuiTesting":"Provide deterministic widget interaction, layout assertions and screenshot testing.",
"Vulkan":"Expose a safe, explicit graphics API layer with validation and resource-lifetime tracking.",
"ColorManagement":"Handle color spaces, profiles and conversions consistently across displays and image formats.",
"FuzzTesting":"Generate adversarial inputs and minimize crashes or invariant violations.",
"PropertyTesting":"Generate inputs to verify general properties rather than only fixed examples.",
"DeterministicTesting":"Control time, randomness, scheduling and external effects to make tests repeatable.",
"DistributedTracing":"Propagate trace context across services and correlate spans with logs and metrics.",
"TelemetryRedaction":"Remove secrets and sensitive fields before telemetry leaves a process.",
"BuildReproducibility":"Record and verify inputs so equivalent builds produce equivalent artifacts.",
"PackageSigning":"Sign packages and verify publisher identity and artifact integrity.",
"VulnerabilityScanner":"Match dependencies and artifacts against vulnerability advisories and policy rules.",
"ArtifactAttestation":"Generate verifiable provenance describing how an artifact was built.",
"ContainerImages":"Build and inspect OCI-compatible images with reproducible layers.",
"ConsensusRaft":"Provide a tested Raft consensus implementation for replicated state machines.",
"FirmwareUpdate":"Verify, stage and recover firmware updates with rollback protection.",
"DeviceTree":"Parse and inspect hardware device-tree descriptions for embedded targets.",
"ModelQuantization":"Convert supported model weights to lower precision with accuracy reporting.",
"DatasetVersioning":"Track immutable dataset snapshots, metadata and lineage for reproducible experiments.",
"OnnxRuntimeBridge":"Run ONNX models through a pluggable inference backend with explicit tensor and device semantics."
}

def humanize(name):
    # preserve acronyms and common compounds in a readable label
    replacements = {
        "Http":"HTTP","Sql":"SQL","Json":"JSON","Xml":"XML","Yaml":"YAML","Toml":"TOML",
        "Csv":"CSV","Tsv":"TSV","Cbor":"CBOR","Bson":"BSON","Avro":"Avro","Grpc":"gRPC",
        "Dns":"DNS","Tls":"TLS","Dtls":"DTLS","Quic":"QUIC","Ssh":"SSH","Smtp":"SMTP",
        "Imap":"IMAP","Ftp":"FTP","Sftp":"SFTP","Mqtt":"MQTT","Amqp":"AMQP","Jwt":"JWT",
        "OAuth":"OAuth","OpenId":"OpenID","Api":"API","Orm":"ORM","Odbc":"ODBC","Cpp":"C++",
        "Ffi":"FFI","CAbi":"C ABI","Posix":"POSIX","Linux":"Linux","Windows":"Windows",
        "Gpu":"GPU","Cpu":"CPU","OpenGl":"OpenGL","Vulkan":"Vulkan","Direct3D":"Direct3D",
        "Metal":"Metal","Svg":"SVG","Png":"PNG","Jpeg":"JPEG","Webp":"WebP","Avif":"AVIF",
        "Midi":"MIDI","Usb":"USB","I2c":"I²C","Spi":"SPI","Uart":"UART","Gpio":"GPIO",
        "Dma":"DMA","Mmio":"MMIO","Adc":"ADC","Dac":"DAC","Can":"CAN","Rtos":"RTOS",
        "Jtag":"JTAG","Ntp":"NTP","Ptp":"PTP","Cidr":"CIDR","Mpsc":"MPSC","Mpmc":"MPMC",
        "Rsa":"RSA","Aes":"AES","Hmac":"HMAC","Sha":"SHA","Blake":"BLAKE","Ed":"Ed",
        "X":"X","Ml":"ML","Nlp":"NLP","Onnx":"ONNX","Cqrs":"CQRS","Sbom":"SBOM",
        "Icu":"ICU","Fft":"FFT","Rfc":"RFC","Iana":"IANA","Cli":"CLI","Lsp":"LSP",
        "Slo":"SLO","Aws":"AWS","Azure":"Azure","Api":"API"
    }
    # token split on known acronym prefixes by trying longest keys
    s = name
    for k,v in sorted(replacements.items(), key=lambda x: -len(x[0])):
        s = s.replace(k, " " + v + " ")
    s = re.sub(r'([a-z])([A-Z])', r'\1 \2', s)
    s = re.sub(r'([A-Z])([A-Z][a-z])', r'\1 \2', s)
    s = re.sub(r'\s+', ' ', s).strip()
    return s

def purpose_for(domain, name):
    if name in purpose_map:
        return purpose_map[name]
    label = humanize(name)
    # Category-aware descriptions make the catalogue actionable, not just a name dump.
    templates = {
    "Core Types, Errors & Diagnostics": f"Provide the {label.lower()} primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.",
    "Collections & Data Structures": f"Implement {label.lower()} with documented complexity, iteration guarantees, memory behavior and safe handling of invalid inputs.",
    "Algorithms & Iteration": f"Provide reusable {label.lower()} algorithms with documented complexity, deterministic behavior where possible and benchmark coverage.",
    "Text, Unicode & Internationalization": f"Support {label.lower()} with Unicode-aware behavior, locale correctness and explicit handling of malformed or unsupported input.",
    "Math, Numerics & Scientific Computing": f"Provide {label.lower()} operations with explicit precision, overflow behavior, numerical-stability notes and optimized fallbacks.",
    "Time, Scheduling & Localization": f"Provide {label.lower()} operations with timezone/version awareness, injectable clocks and deterministic test support where relevant.",
    "Filesystem, Storage & Data Access": f"Provide cross-platform {label.lower()} operations with clear atomicity, permissions, streaming and failure semantics.",
    "Serialization, Schemas & Data Formats": f"Encode, decode, validate or transform {label.lower()} data with streaming support, resource limits and compatibility tests.",
    "Networking & Internet Protocols": f"Implement {label.lower()} client/server or protocol primitives with timeouts, cancellation, bounded buffers and conformance tests.",
    "Web, APIs & Backend Frameworks": f"Provide {label.lower()} building blocks for secure, observable web services with sensible defaults and integration points.",
    "Databases, Querying & Data Systems": f"Provide {label.lower()} connectivity or data-management capabilities with transaction semantics, pooling, observability and failure recovery.",
    "Security, Cryptography & Identity": f"Provide {label.lower()} using reviewed algorithms and secure defaults; document threat assumptions and include known-answer/security tests.",
    "Concurrency, Async & Parallelism": f"Provide {label.lower()} primitives with explicit cancellation, fairness, memory-ordering and shutdown semantics.",
    "Operating Systems, Processes & FFI": f"Expose {label.lower()} through a portable abstraction or carefully isolated native interface with explicit ownership and error handling.",
    "GUI, Desktop & Application UI": f"Provide {label.lower()} UI capabilities with keyboard support, accessibility semantics, DPI awareness, theming and automated tests.",
    "Graphics, Imaging, Audio & Video": f"Provide {label.lower()} rendering or media processing with explicit resource lifetimes, color/format handling and hardware fallback paths.",
    "Testing, Quality & Verification": f"Help developers validate {label.lower()} behavior through repeatable tests, actionable reports and CI-friendly output.",
    "Observability, Diagnostics & Performance": f"Provide {label.lower()} instrumentation with low overhead, configurable sampling, privacy controls and standard export formats.",
    "Cloud, Distributed Systems & Deployment": f"Provide {label.lower()} distributed/cloud functionality with retries, idempotency, observability and provider-neutral interfaces where practical.",
    "Developer Tools, Build & Package Ecosystem": f"Provide {label.lower()} tooling for reproducible, secure and ergonomic development workflows, with machine-readable output.",
    "Embedded, Hardware & Edge Computing": f"Provide {label.lower()} hardware or firmware support with deterministic behavior, constrained-memory options and real-device tests.",
    "AI, Machine Learning & Data Engineering": f"Provide {label.lower()} data or ML capabilities with explicit tensor/schema contracts, reproducible inputs and CPU/device fallback behavior."
    }
    return templates[domain]

def priority_for(domain, name):
    p0_names = {"Option","Result","ErrorContext","DiagnosticEngine","Utf8","Locale","Clock","Path","AtomicFile","Json","BinaryReader","Tcp","Tls","HttpCore","SqlCore","DatabasePool","SecureRandom","Hashing","AsyncCore","Cancellation","Mutex","Environment","ProcessSpawn","ForeignFunctionInterface","UnitTesting","PropertyTesting","StructuredLogging","Tracing","BuildReproducibility","PackageResolver","CodeFormatter","LanguageServerProtocol","GuiCore","WindowManagement","WidgetCore","AccessibilityTree"}
    if name in p0_names or domain == "Core Types, Errors & Diagnostics":
        return "P0 - Launch critical"
    if domain in ["Security, Cryptography & Identity","Testing, Quality & Verification","Developer Tools, Build & Package Ecosystem"]:
        return "P1 - Launch differentiator"
    if domain in ["GUI, Desktop & Application UI"] and name in ["GuiCore","WindowManagement","WidgetCore","LayoutFlex","LayoutGrid","ThemeEngine","AccessibilityTree","ReactiveState","GuiTesting"]:
        return "P0 - Launch critical"
    if domain in ["Networking & Internet Protocols","Databases, Querying & Data Systems","Filesystem, Storage & Data Access","Text, Unicode & Internationalization"]:
        return "P1 - Launch differentiator"
    return "P2 - Post-launch / specialist"

def tier_for(domain, name):
    core_domains = ["Core Types, Errors & Diagnostics"]
    core_names = {"Collections & Data Structures":["ArrayList","HashMap","HashSet","Deque","RingBuffer"],
                  "Text, Unicode & Internationalization":["Utf8","UnicodeNormalization","Locale"],
                  "Time, Scheduling & Localization":["Clock","Duration","Instant","Date","TimeOfDay"],
                  "Filesystem, Storage & Data Access":["Path","AtomicFile"],
                  "Serialization, Schemas & Data Formats":["Json","BinaryReader","BinaryWriter"],
                  "Networking & Internet Protocols":["Tcp","Udp"],
                  "Security, Cryptography & Identity":["SecureRandom","Hashing"],
                  "Concurrency, Async & Parallelism":["AsyncCore","Mutex","AtomicOperations","Cancellation"],
                  "Operating Systems, Processes & FFI":["Environment","ProcessSpawn","SystemInfo","ForeignFunctionInterface"],
                  "Testing, Quality & Verification":["UnitTesting"],
                  "Observability, Diagnostics & Performance":["StructuredLogging"],
                  "Developer Tools, Build & Package Ecosystem":["CliArguments","BuildGraph","PackageResolver","CodeFormatter","LanguageServerProtocol"]}
    if domain in core_domains:
        return "Core stdlib candidate"
    if name in core_names.get(domain, []):
        return "Core stdlib candidate"
    if domain in ["GUI, Desktop & Application UI"] and name in ["GuiCore","WidgetCore","WindowManagement","LayoutFlex","LayoutGrid"]:
        return "SDK flagship (optional component)"
    if domain in ["Developer Tools, Build & Package Ecosystem"]:
        return "SDK tool / package"
    return "Official library package"

def effort_for(domain):
    if domain in ["Core Types, Errors & Diagnostics","Collections & Data Structures","Text, Unicode & Internationalization","Time, Scheduling & Localization"]:
        return "S–M"
    if domain in ["Security, Cryptography & Identity","Graphics, Imaging, Audio & Video","Cloud, Distributed Systems & Deployment","AI, Machine Learning & Data Engineering","Embedded, Hardware & Edge Computing"]:
        return "L–XL"
    if domain in ["GUI, Desktop & Application UI","Databases, Querying & Data Systems","Networking & Internet Protocols"]:
        return "M–XL"
    return "M–L"

rows=[]
idx=1
for domain, names in clean_domains.items():
    layer, domain_mission, quality = domain_details[domain]
    for name in names:
        label=humanize(name)
        purpose=purpose_for(domain,name)
        priority=priority_for(domain,name)
        tier=tier_for(domain,name)
        rows.append({
            "ID": f"NVL-{idx:03d}",
            "Domain": domain,
            "Proposed library / package": label,
            "Suggested import / package slug": re.sub(r'(?<!^)(?=[A-Z])','-',name).lower().replace("_","-"),
            "What it should do": purpose,
            "Developer problem / opportunity": f"Reduce duplicated implementation and inconsistent behavior around {label.lower()}; provide a supported, documented Noctivue-native option.",
            "Suggested SDK placement": tier,
            "Priority": priority,
            "Estimated engineering effort": effort_for(domain),
            "Likely implementation": "Noctivue API with Rust implementation initially; replace internals with Noctivue as self-hosting matures where practical.",
            "Key design requirements": quality,
            "Dependencies / integration": "Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.",
            "Platform considerations": "Windows, Linux and macOS baseline; declare unsupported targets explicitly; add WASM/embedded only where meaningful.",
            "Minimum quality gate": "API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.",
            "Suggested release stage": "Before 1.0" if priority.startswith("P0") else ("Launch 1.x" if priority.startswith("P1") else "Post-launch"),
            "Competitive opportunity": "Consistent official API, secure defaults, clear diagnostics, predictable performance and first-party maintenance.",
            "Status": "Proposed",
            "Owner": "Unassigned",
            "Notes": ""
        })
        idx+=1

master = pd.DataFrame(rows)
assert len(master)==700

# Summary sheet
summary = master.groupby("Domain", sort=False).agg(
    Planned_Libraries=("ID","count"),
    P0_Launch_Critical=("Priority", lambda s: (s=="P0 - Launch critical").sum()),
    P1_Launch_Differentiator=("Priority", lambda s: (s=="P1 - Launch differentiator").sum()),
    P2_Specialist=("Priority", lambda s: (s=="P2 - Post-launch / specialist").sum())
).reset_index()
summary["Domain purpose"] = summary["Domain"].map(lambda d: domain_details[d][1])
summary["Suggested focus"] = summary["Domain"].map(lambda d: domain_details[d][2])

# Roadmap
roadmap_rows = [
["Stage 0","Architecture and policy","Define package/module counting rules, semantic versioning, API stability, support windows, platform matrix, security policy and deprecation policy.","Before large-scale library production","Avoids reaching 700 low-quality or inconsistently versioned packages.","Published policies; package template; CI template; API review checklist."],
["Stage 1","Core contracts","Finalize error model, strings/Unicode, collections, time, filesystem, I/O, concurrency primitives, FFI and diagnostics.","P0","These are dependencies for nearly every other library.","Cross-platform conformance suite; stable core API; compatibility tests."],
["Stage 2","Developer experience","Complete compiler diagnostics, package manager, lockfiles, build cache, formatter, linter, test runner, docs generator and LSP.","P0/P1","A productive toolchain is more defensible than a large catalogue alone.","Clean install; offline build; reproducible build; IDE smoke tests."],
["Stage 3","Application foundations","Deliver HTTP/TLS, serialization, database drivers, logging/tracing, GUI core, widgets, accessibility and testing utilities.","P0/P1","Lets early adopters build useful applications without assembling many unrelated dependencies.","Reference desktop app, API service and database-backed application."],
["Stage 4","Library expansion","Expand networking, databases, media, cloud, scientific, embedded and AI/data libraries based on real use cases.","P1/P2","Build depth where developers have demonstrated demand; do not chase counts with thin wrappers.","Usage telemetry with consent; issue trends; package quality scorecards."],
["Stage 5","Release hardening","Run security reviews, fuzzing, performance benchmarks, compatibility tests, documentation audits and package-registry load tests.","Release gate","Prevents a large but fragile ecosystem from damaging trust.","No unresolved critical issues; support matrix tested; incident response ready."],
["Stage 6","Public launch","Publish stable SDK channels, official registry, docs, examples, migration guides, contribution process and support commitments.","Launch","Make adoption and maintenance sustainable.","Install-to-first-app onboarding tested by new users."]
]
roadmap = pd.DataFrame(roadmap_rows, columns=["Stage","Workstream","Scope","Priority","Why it matters","Exit criteria"])

# Quality policy sheet
quality_rows = [
["Counting policy","Count independently versioned, documented packages with a stable public purpose. Do not count every namespace, alias, wrapper or generated binding as a separate library."],
["Stdlib boundary","Keep the compiler-mandatory core small. Ship broad official libraries as separately versioned packages in the SDK/registry; make optional components installable."],
["API consistency","Publish naming, error, async, cancellation, configuration, ownership, streaming and versioning conventions before many packages are written."],
["Security-sensitive code","Do not design novel cryptography. Use reviewed implementations, publish threat models, run known-answer tests and obtain external review."],
["Platform support","Every package must declare tested platforms and feature limitations. Avoid claiming cross-platform support based only on successful compilation."],
["Documentation","Every stable package needs a purpose statement, quick start, complete public API reference, examples, error behavior and migration notes."],
["Testing","Require unit and integration tests; add fuzzing/property testing for parsers, codecs, protocol handlers and other untrusted-input boundaries."],
["Performance","Benchmark only where performance is part of the promise. Publish methodology, hardware, compiler version and baseline comparisons."],
["Compatibility","Use semantic versioning, deprecation windows, lockfiles and a documented support policy. Test upgrade paths."],
["Dependencies","Minimize dependency trees, audit licenses and transitive dependencies, pin or lock reproducible inputs and publish provenance."],
["Supply chain","Sign packages and release artifacts; produce SBOMs and build provenance; protect publishing credentials and registry accounts."],
["Observability","Libraries should expose structured errors and useful instrumentation without forcing a particular logging or telemetry backend."],
["Accessibility","GUI packages must include keyboard navigation, accessible semantics, high-DPI behavior, localization and automated accessibility tests."],
["Privacy","Telemetry must be opt-in or clearly governed, minimize collection, redact secrets and document data flows."],
["Maintenance","Every stable package needs an owner, issue triage expectations, security contact and an explicit maintenance status."]
]
quality = pd.DataFrame(quality_rows, columns=["Policy area","Recommended Noctivue standard"])

# Competitive differentiators sheet
differentiators = [
["Unified cancellation and deadlines","A common cancellation/deadline contract shared by async tasks, HTTP, database, filesystem and GUI APIs.","P0","Avoids each library inventing incompatible timeout and cancellation behavior."],
["Deterministic testing toolkit","Injectable clocks, seeded randomness, scheduler control, fake filesystem/network and hermetic test fixtures.","P1","Makes flaky tests and timing-sensitive bugs easier to reproduce."],
["First-party observability contract","One structured event, trace context and metrics model across runtime and official libraries.","P1","Prevents fragmented logging/tracing conventions and simplifies production support."],
["Secure-by-default package ecosystem","Signed packages, lockfiles, provenance, SBOMs, advisory feeds and dependency policy enforcement.","P1","Improves trust in the ecosystem and reduces supply-chain blind spots."],
["Typed configuration and secrets","Schema-validated config, source precedence, secret redaction and rotation hooks.","P1","Reduces custom, inconsistent configuration and secret-handling code."],
["Cross-platform GUI accessibility","Consistent accessibility tree, keyboard navigation, screen-reader semantics and DPI scaling in the core toolkit.","P1","Accessibility is often bolted on late; make it a design constraint."],
["Schema-first application development","Shared schemas for validation, serialization, database mapping, API docs and client generation.","P1","Reduces duplicated model definitions and drift between layers."],
["Safe FFI and ABI tooling","Header/import generation, ABI layout checks, ownership wrappers and integration tests.","P1","Makes adoption easier where valuable native libraries already exist."],
["Reproducible build and artifact pipeline","Hermetic build options, deterministic dependency resolution, artifact hashes and provenance attestations.","P1","Improves reliability for teams and enterprise deployment."],
["Unified GUI + backend developer workflow","Shared types, validation, serialization and generated clients across desktop and server projects.","P2","Makes full-stack development in one language more compelling."],
["Incremental compiler and build graph","Fine-grained dependency tracking, persistent caches and explainable rebuild reasons.","P1","Shortens edit-build-test loops in large projects."],
["Library quality scorecards","Publish compatibility, docs, tests, platform support, security review and maintenance status for every official package.","P1","Makes a 700-package catalogue trustworthy and navigable."],
["Resource-aware APIs","Explicit limits and budgets for memory, buffers, tasks, recursion, decompression and request bodies.","P1","Helps avoid denial-of-service and resource exhaustion classes of bugs."],
["Portable SIMD and acceleration dispatch","One API with scalar fallback and architecture-specific acceleration selected safely.","P2","Provides performance without forcing users to write architecture-specific code."],
["Native application packaging","Create signed, platform-appropriate installers and update channels from the same project manifest.","P2","Reduces friction between writing an application and distributing it."]
]
diff = pd.DataFrame(differentiators, columns=["Differentiator","What to build","Priority","Why it matters"])

# Sources / grounding
sources = pd.DataFrame([
["Rust Standard Library documentation","https://doc.rust-lang.org/std/","Useful reference for a deliberately focused foundational standard library and portable abstractions."],
["Rust Library Team aspirations","https://blog.rust-lang.org/inside-rust/2022/04/20/libs-aspirations/","Highlights recurring library-level needs such as async traits, allocators, portable SIMD, testing and safer low-level APIs."],
["Rust API Guidelines","https://rust-lang.github.io/api-guidelines/","Reference for consistent, idiomatic, interoperable public library APIs."],
["OWASP Top 10:2025 - Software Supply Chain Failures","https://top10.owasp.org/2025/A03_2025-Software_Supply_Chain_Failures/","Supports package integrity, build provenance, artifact signing, repository security and ongoing dependency maintenance."],
["National Academies Cyber Hard Problems 2025","https://nap.nationalacademies.org/resource/29056/CyberHardProblems-2025.pdf","Discusses assurance evidence, secure composition and software supply-chain visibility."]
], columns=["Reference","URL","How it informs this plan"])

readme_rows = [
["Workbook purpose","A proposed catalogue of 700 Noctivue libraries/packages, with purpose, placement, priority, effort, integration notes and quality gates."],
["Important terminology","The 700 entries are proposed independently useful libraries/packages. They are not a recommendation to place all 700 in a compiler-mandatory standard library."],
["How to use the catalogue","Filter by Domain, Priority, Suggested SDK placement or Suggested release stage. Assign owners and update Status as work progresses."],
["Priority meanings","P0 = required for a credible first public release; P1 = high-value launch differentiator; P2 = specialist or post-launch expansion."],
["Effort meanings","S–M, M–L, M–XL and L–XL are rough relative estimates, not person-week commitments. Actual effort depends on existing Noctivue abstractions and target platforms."],
["Implementation guidance","Because Noctivue is currently implemented in Rust, a practical path is to expose stable Noctivue APIs backed by Rust initially, while keeping public contracts independent of Rust implementation details."],
["Do not overclaim","A package should not be marked stable until documented, tested on declared platforms, reviewed for security where relevant, and supported by a named maintainer."],
["Count discipline","Do not inflate the count by splitting trivial functions into packages, counting aliases, or duplicating the same capability across platform wrappers."],
["Suggested launch strategy","Launch with a smaller stable core plus a broad, quality-graded official package catalogue. Mark experimental packages clearly and keep them out of stable compatibility promises."]
]
readme = pd.DataFrame(readme_rows, columns=["Topic","Guidance"])

# Create workbook
out = "/mnt/data/Noctivue_700_Library_Blueprint.xlsx"
with pd.ExcelWriter(out, engine="openpyxl") as writer:
    readme.to_excel(writer, sheet_name="START HERE", index=False)
    master.to_excel(writer, sheet_name="700 Library Catalogue", index=False)
    summary.to_excel(writer, sheet_name="Domain Summary", index=False)
    roadmap.to_excel(writer, sheet_name="Roadmap", index=False)
    quality.to_excel(writer, sheet_name="Quality Standards", index=False)
    diff.to_excel(writer, sheet_name="Competitive Edge", index=False)
    sources.to_excel(writer, sheet_name="References", index=False)

wb = load_workbook(out)
header_fill = PatternFill("solid", fgColor="172B4D")
header_font = Font(color="FFFFFF", bold=True)
thin_gray = Side(style="thin", color="D9E2F3")
for ws in wb.worksheets:
    ws.freeze_panes = "A2"
    ws.auto_filter.ref = ws.dimensions
    ws.sheet_view.showGridLines = False
    for cell in ws[1]:
        cell.fill = header_fill
        cell.font = header_font
        cell.alignment = Alignment(vertical="center", wrap_text=True)
    ws.row_dimensions[1].height = 32
    for row in ws.iter_rows(min_row=2):
        for cell in row:
            cell.alignment = Alignment(vertical="top", wrap_text=True)
            cell.border = Border(bottom=thin_gray)
    # sensible default row heights
    for r in range(2, ws.max_row+1):
        ws.row_dimensions[r].height = 48 if ws.title == "700 Library Catalogue" else 36

# Column widths for master
ws = wb["700 Library Catalogue"]
widths = {
"A":12,"B":38,"C":30,"D":32,"E":62,"F":55,"G":28,"H":26,"I":22,
"J":58,"K":58,"L":55,"M":40,"N":65,"O":25,"P":52,"Q":18,"R":20,"S":28
}
for col,w in widths.items():
    ws.column_dimensions[col].width=w
# Add Excel table
tab = Table(displayName="NoctivueLibraryCatalogue", ref=ws.dimensions)
tab.tableStyleInfo = TableStyleInfo(name="TableStyleMedium2", showFirstColumn=False, showLastColumn=False, showRowStripes=True, showColumnStripes=False)
ws.add_table(tab)
# Priority and status validations
dv_priority = DataValidation(type="list", formula1='"P0 - Launch critical,P1 - Launch differentiator,P2 - Post-launch / specialist"', allow_blank=True)
ws.add_data_validation(dv_priority)
dv_priority.add(f"H2:H{ws.max_row}")
dv_status = DataValidation(type="list", formula1='"Proposed,Planned,In design,In development,Alpha,Beta,Stable,Deprecated,Blocked"', allow_blank=True)
ws.add_data_validation(dv_status)
dv_status.add(f"Q2:Q{ws.max_row}")
# widths for other sheets
for sheet_name in ["START HERE","Domain Summary","Roadmap","Quality Standards","Competitive Edge","References"]:
    sh=wb[sheet_name]
    for col_cells in sh.columns:
        col_letter=get_column_letter(col_cells[0].column)
        max_len=max(len(str(c.value or "")) for c in col_cells[:min(sh.max_row,30)])
        sh.column_dimensions[col_letter].width=min(max(max_len+3,18),65)
    if sheet_name=="START HERE":
        sh.column_dimensions["A"].width=28
        sh.column_dimensions["B"].width=110
    elif sheet_name=="Domain Summary":
        sh.column_dimensions["A"].width=42
        sh.column_dimensions["F"].width=65
        sh.column_dimensions["G"].width=65
    elif sheet_name=="Roadmap":
        for c,w in {"A":18,"B":30,"C":75,"D":25,"E":65,"F":65}.items(): sh.column_dimensions[c].width=w
    elif sheet_name=="Quality Standards":
        sh.column_dimensions["A"].width=28; sh.column_dimensions["B"].width=110
    elif sheet_name=="Competitive Edge":
        sh.column_dimensions["A"].width=42; sh.column_dimensions["B"].width=100; sh.column_dimensions["C"].width=25; sh.column_dimensions["D"].width=75
    elif sheet_name=="References":
        sh.column_dimensions["A"].width=45; sh.column_dimensions["B"].width=85; sh.column_dimensions["C"].width=100
# Conditional formatting for priority
ws.conditional_formatting.add(f"H2:H{ws.max_row}", ColorScaleRule(start_type='min', start_color='FCE4D6', mid_type='percentile', mid_value=50, mid_color='FFF2CC', end_type='max', end_color='E2F0D9'))
wb.save(out)

# Verify
wb2=load_workbook(out, read_only=True)
assert wb2["700 Library Catalogue"].max_row == 701
assert wb2["700 Library Catalogue"].max_column == 19
print(f"Created {out}")
print(f"Catalogue entries: {wb2['700 Library Catalogue'].max_row-1}")
print(f"Domains: {len(clean_domains)}")
print(f"Sheets: {wb2.sheetnames}")
