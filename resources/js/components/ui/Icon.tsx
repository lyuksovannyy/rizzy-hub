import { useId, useSyncExternalStore } from 'react';
import type { CSSProperties, ReactNode } from 'react';
import {
    Activity,
    CircleUser,
    CircleUserDuotone,
    CircleUserFill,
    CircleUserPixelated,
    PanelLeft,
    PanelTop,
    PanelTopDuotone,
    PanelTopFill,
    PanelTopPixelated,
    PanelLeftDuotone,
    PanelLeftFill,
    PanelLeftPixelated,
    ShieldCheck,
    ShieldCheckDuotone,
    ShieldCheckFill,
    ShieldCheckPixelated,
    ChevronRight,
    ChevronRightDuotone,
    ChevronRightPixelated,
    Package,
    PackageDuotone,
    PackageFill,
    PackagePixelated,
    ActivityDuotone,
    ActivityPixelated,
    Archive,
    ArchiveDuotone,
    ArchiveFill,
    ArchivePixelated,
    ArrowDown,
    ArrowLeft,
    ArrowLeftDuotone,
    ArrowLeftPixelated,
    ArrowDownDuotone,
    ArrowDownPixelated,
    ArrowUp,
    ArrowUpDown,
    ArrowUpDownDuotone,
    ArrowUpDownPixelated,
    ArrowUpDuotone,
    ArrowUpPixelated,
    Bookmark,
    BookmarkDuotone,
    BookmarkFill,
    BookmarkPixelated,
    Box,
    BoxDuotone,
    BoxFill,
    BoxPixelated,
    Check,
    CheckDuotone,
    CheckPixelated,
    Columns3,
    Columns3Duotone,
    Columns3Fill,
    Columns3Pixelated,
    Copy,
    CopyDuotone,
    CopyFill,
    CopyPixelated,
    ChevronDown,
    ChevronDownDuotone,
    ChevronDownPixelated,
    CircleAlert,
    CircleAlertDuotone,
    CircleAlertFill,
    CircleAlertPixelated,
    Clock,
    ClockDuotone,
    ClockFill,
    ClockPixelated,
    Cloud,
    CloudDuotone,
    CloudFill,
    CloudPixelated,
    Code,
    CodeDuotone,
    CodePixelated,
    Eye,
    EyeDuotone,
    EyeFill,
    EyePixelated,
    FilePen,
    FilePenDuotone,
    FilePenPixelated,
    Folders,
    FoldersDuotone,
    FoldersFill,
    FoldersPixelated,
    Funnel,
    FunnelDuotone,
    FunnelFill,
    FunnelPixelated,
    GitBranch,
    GitBranchDuotone,
    GitBranchFill,
    GitBranchPixelated,
    Globe,
    GlobeDuotone,
    GlobePixelated,
    GripVertical,
    GripVerticalDuotone,
    GripVerticalPixelated,
    House,
    Images,
    ImagesDuotone,
    ImagesPixelated,
    Info,
    InfoDuotone,
    InfoFill,
    InfoPixelated,
    HouseDuotone,
    HouseFill,
    HousePixelated,
    Laptop,
    LaptopDuotone,
    LaptopFill,
    LaptopPixelated,
    Layers2,
    Layers2Duotone,
    Layers2Fill,
    Layers2Pixelated,
    LayoutGrid,
    LayoutGridDuotone,
    LayoutGridFill,
    LayoutGridPixelated,
    Link,
    LinkDuotone,
    LinkPixelated,
    Lock,
    LockDuotone,
    LockFill,
    LockOpen,
    LockOpenDuotone,
    LockOpenFill,
    LockOpenPixelated,
    LockPixelated,
    LogOut,
    LogOutDuotone,
    LogOutPixelated,
    Menu,
    MenuDuotone,
    MenuPixelated,
    Moon,
    MoonDuotone,
    MoonFill,
    MoonPixelated,
    Plus,
    PlusDuotone,
    PlusPixelated,
    Image as ImageIcon,
    ImageDuotone,
    ImagePixelated,
    Search,
    SearchDuotone,
    SearchFill,
    SearchPixelated,
    Server,
    ServerDuotone,
    ServerFill,
    ServerPixelated,
    Settings,
    SettingsDuotone,
    SettingsFill,
    SettingsPixelated,
    Shield,
    ShieldDuotone,
    ShieldFill,
    ShieldPixelated,
    Sparkles,
    SparklesDuotone,
    SparklesFill,
    SparklesPixelated,
    SquareArrowOutUpRight,
    SquareArrowOutUpRightDuotone,
    SquareArrowOutUpRightPixelated,
    Sun,
    SunDuotone,
    SunFill,
    SunPixelated,
    Tag,
    TagDuotone,
    TagFill,
    TagPixelated,
    Trash2,
    Trash2Duotone,
    Trash2Fill,
    Trash2Pixelated,
    UnfoldHorizontal,
    UnfoldHorizontalDuotone,
    UnfoldHorizontalPixelated,
    Wifi,
    WifiDuotone,
    WifiPixelated,
    X,
    XDuotone,
    XPixelated,
    CircleQuestionMark,
    CircleQuestionMarkDuotone,
    CircleQuestionMarkFill,
    CircleQuestionMarkPixelated,
    CircleX,
    CircleXDuotone,
    CircleXFill,
    CircleXPixelated,
    TriangleAlert,
    TriangleAlertDuotone,
    TriangleAlertFill,
    TriangleAlertPixelated,
    ClockAlert,
    ClockAlertDuotone,
    ClockAlertPixelated,
    RefreshCw,
    RefreshCwDuotone,
    RefreshCwPixelated,
    CloudDownload,
    CloudDownloadDuotone,
    CloudDownloadPixelated,
    CloudUpload,
    CloudUploadDuotone,
    CloudUploadPixelated,
    History as HistoryIcon,
    HistoryDuotone,
    HistoryPixelated,
    CircleDot,
    CircleDotDuotone,
    CircleDotFill,
    CircleDotPixelated,
    CircleCheck,
    CircleCheckDuotone,
    CircleCheckFill,
    CircleCheckPixelated,
    CircleStop,
    CircleStopDuotone,
    CircleStopFill,
    CircleStopPixelated,
    Pause,
    PauseDuotone,
    PauseFill,
    PausePixelated,
    Minus,
    MinusDuotone,
    MinusPixelated,
    ArrowDownToLine,
    ArrowDownToLineDuotone,
    ArrowDownToLinePixelated,
    ArrowUpFromLine,
    ArrowUpFromLineDuotone,
    ArrowUpFromLinePixelated,
    Pencil,
    PencilDuotone,
    PencilFill,
    PencilPixelated,
    Folder,
    FolderDuotone,
    FolderFill,
    FolderPixelated,
    FolderPlus,
    FolderPlusDuotone,
    FolderPlusFill,
    FolderPlusPixelated,
    File as FileIcon,
    FileDuotone,
    FileFill,
    FilePixelated,
    Terminal,
    TerminalDuotone,
    TerminalPixelated,
    Play,
    PlayDuotone,
    PlayFill,
    PlayPixelated,
    ServerCog,
    ServerCogDuotone,
    ServerCogPixelated,
    Send,
    SendDuotone,
    SendFill,
    SendPixelated,
    SlidersHorizontal,
    SlidersHorizontalDuotone,
    SlidersHorizontalPixelated,
    Star,
    StarDuotone,
    StarFill,
    StarPixelated,
    Heart,
    HeartDuotone,
    HeartFill,
    HeartPixelated,
    Mail,
    MailDuotone,
    MailFill,
    MailPixelated,
    Camera,
    CameraPixelated,
    Zap,
    ZapDuotone,
    ZapFill,
    ZapPixelated,
    Film,
    FilmDuotone,
    FilmFill,
    FilmPixelated,
    ShoppingCart,
    ShoppingCartDuotone,
    ShoppingCartFill,
    ShoppingCartPixelated,
    Printer,
    PrinterDuotone,
    PrinterFill,
    PrinterPixelated,
    Library,
    LibraryDuotone,
    LibraryFill,
    Map as MapIcon,
    MapDuotone,
    MapFill,
    MapPixelated,
    Wallet,
    WalletDuotone,
    WalletFill,
    WalletPixelated,
    Tv,
    TvDuotone,
    TvFill,
    TvPixelated,
    Gift,
    GiftDuotone,
    GiftFill,
    GiftPixelated,
    Puzzle,
    PuzzleDuotone,
    PuzzleFill,
    Calendar,
    CalendarDuotone,
    CalendarFill,
    CalendarPixelated,
    MessageCircle,
    MessageCircleDuotone,
    MessageCircleFill,
    MessageCirclePixelated,
    Users,
    UsersDuotone,
    UsersPixelated,
    Flag,
    FlagDuotone,
    FlagFill,
    FlagPixelated,
    ChartLine,
    ChartLineDuotone,
    ChartLinePixelated,
    Inbox,
    InboxDuotone,
    InboxFill,
    InboxPixelated,
    Phone,
    PhoneDuotone,
    PhoneFill,
    PhonePixelated,
    Video,
    VideoDuotone,
    VideoFill,
    VideoPixelated,
    Compass,
    CompassDuotone,
    CompassFill,
    CompassPixelated,
    Truck,
    TruckDuotone,
    TruckFill,
    TruckPixelated,
    Mic,
    MicDuotone,
    MicPixelated,
} from 'runeicons-react';

import type { IconComponent, IconProps } from 'runeicons-react';

import { appearanceEvent } from '@/lib/appearance';

type Style = 'normal' | 'duotone' | 'fill' | 'pixelated';

// The set has no ellipsis, and a grip reads as a drag handle on a card, so "more" is drawn here.
const Ellipsis: IconComponent = ({ size = 24 }: IconProps) => (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor">
        <circle cx="5" cy="12" r="1.75" />
        <circle cx="12" cy="12" r="1.75" />
        <circle cx="19" cy="12" r="1.75" />
    </svg>
);

const EllipsisPixelated: IconComponent = ({ size = 24 }: IconProps) => (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor">
        <rect x="3" y="10" width="4" height="4" />
        <rect x="10" y="10" width="4" height="4" />
        <rect x="17" y="10" width="4" height="4" />
    </svg>
);

// The set only has a crossed-out bell.
const bell = (fill: string): IconComponent =>
    function Bell({ size = 24 }: IconProps) {
        return (
            <svg
                width={size}
                height={size}
                viewBox="0 0 24 24"
                fill={fill}
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
                strokeLinejoin="round"
            >
                <path d="M6 9.5a6 6 0 0 1 12 0c0 5 2 6.5 2 7.5H4c0-1 2-2.5 2-7.5Z" />
                <path d="M9.75 20a2.5 2.5 0 0 0 4.5 0" fill="none" />
            </svg>
        );
    };
// Nor has it a drive or a database.
const Drive: IconComponent = ({ size = 24 }: IconProps) => (
    <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
    >
        <path d="M6.5 5h11l3.5 8v4.5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V13l3.5-8ZM3 13h18" />
        <path d="M7 16.25h.01M10.5 16.25h.01" />
    </svg>
);

const Cylinder: IconComponent = ({ size = 24 }: IconProps) => (
    <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
    >
        <ellipse cx="12" cy="6" rx="7.5" ry="2.75" />
        <path d="M4.5 6v12c0 1.5 3.4 2.75 7.5 2.75s7.5-1.25 7.5-2.75V6" />
        <path d="M4.5 12c0 1.5 3.4 2.75 7.5 2.75s7.5-1.25 7.5-2.75" />
    </svg>
);

// Its weak signal is two dots at 14px, and says "weak" rather than "gone".
const NoSignal: IconComponent = ({ size = 24 }: IconProps) => (
    <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
    >
        <path d="M3.5 10a12.5 12.5 0 0 1 17 0M7.5 14.5a6.5 6.5 0 0 1 9 0" />
        <path d="M12 19h.01" strokeWidth="2" />
        <path d="m4.5 4 15 16" />
    </svg>
);

const Bell = bell('none');
const BellFill = bell('currentColor');

/**
 * The only file that imports an icon set. Pages ask for icons by name, so switching
 * sets later means remapping this table and nothing else. A style an icon lacks falls
 * back to its normal outline.
 */
const icons = {
    apps: { normal: Package, duotone: PackageDuotone, fill: PackageFill, pixelated: PackagePixelated },
    activity: { normal: Activity, duotone: ActivityDuotone, pixelated: ActivityPixelated },
    add: { normal: Plus, duotone: PlusDuotone, pixelated: PlusPixelated },
    ai: { normal: Sparkles, duotone: SparklesDuotone, fill: SparklesFill, pixelated: SparklesPixelated },
    back: { normal: ArrowLeft, duotone: ArrowLeftDuotone, pixelated: ArrowLeftPixelated },
    backups: { normal: Archive, duotone: ArchiveDuotone, fill: ArchiveFill, pixelated: ArchivePixelated },
    bell: { normal: Bell, fill: BellFill },
    bookmark: { normal: Bookmark, duotone: BookmarkDuotone, fill: BookmarkFill, pixelated: BookmarkPixelated },
    check: { normal: Check, duotone: CheckDuotone, pixelated: CheckPixelated },
    chevronRight: { normal: ChevronRight, duotone: ChevronRightDuotone, pixelated: ChevronRightPixelated },
    chevron: { normal: ChevronDown, duotone: ChevronDownDuotone, pixelated: ChevronDownPixelated },
    clock: { normal: Clock, duotone: ClockDuotone, fill: ClockFill, pixelated: ClockPixelated },
    close: { normal: X, duotone: XDuotone, pixelated: XPixelated },
    code: { normal: Code, duotone: CodeDuotone, pixelated: CodePixelated },
    columns: { normal: Columns3, duotone: Columns3Duotone, fill: Columns3Fill, pixelated: Columns3Pixelated },
    copy: { normal: Copy, duotone: CopyDuotone, fill: CopyFill, pixelated: CopyPixelated },
    containers: { normal: Box, duotone: BoxDuotone, fill: BoxFill, pixelated: BoxPixelated },
    dark: { normal: Moon, duotone: MoonDuotone, fill: MoonFill, pixelated: MoonPixelated },
    databases: { normal: Cylinder },
    delete: { normal: Trash2, duotone: Trash2Duotone, fill: Trash2Fill, pixelated: Trash2Pixelated },
    domains: { normal: Globe, duotone: GlobeDuotone, pixelated: GlobePixelated },
    down: { normal: ArrowDown, duotone: ArrowDownDuotone, pixelated: ArrowDownPixelated },
    eye: { normal: Eye, duotone: EyeDuotone, fill: EyeFill, pixelated: EyePixelated },
    filter: { normal: Funnel, duotone: FunnelDuotone, fill: FunnelFill, pixelated: FunnelPixelated },
    git: { normal: GitBranch, duotone: GitBranchDuotone, fill: GitBranchFill, pixelated: GitBranchPixelated },
    grid: { normal: LayoutGrid, duotone: LayoutGridDuotone, fill: LayoutGridFill, pixelated: LayoutGridPixelated },
    group: { normal: Layers2, duotone: Layers2Duotone, fill: Layers2Fill, pixelated: Layers2Pixelated },
    grip: { normal: GripVertical, duotone: GripVerticalDuotone, pixelated: GripVerticalPixelated },
    home: { normal: House, duotone: HouseDuotone, fill: HouseFill, pixelated: HousePixelated },
    hosts: { normal: Link, duotone: LinkDuotone, pixelated: LinkPixelated },
    image: { normal: ImageIcon, duotone: ImageDuotone, pixelated: ImagePixelated },
    images: { normal: Images, duotone: ImagesDuotone, pixelated: ImagesPixelated },
    info: { normal: Info, duotone: InfoDuotone, fill: InfoFill, pixelated: InfoPixelated },
    light: { normal: Sun, duotone: SunDuotone, fill: SunFill, pixelated: SunPixelated },
    link: {
        normal: SquareArrowOutUpRight,
        duotone: SquareArrowOutUpRightDuotone,
        pixelated: SquareArrowOutUpRightPixelated,
    },
    localDns: { normal: Wifi, duotone: WifiDuotone, pixelated: WifiPixelated },
    lock: { normal: Lock, duotone: LockDuotone, fill: LockFill, pixelated: LockPixelated },
    logout: { normal: LogOut, duotone: LogOutDuotone, pixelated: LogOutPixelated },
    menu: { normal: Menu, duotone: MenuDuotone, pixelated: MenuPixelated },
    more: { normal: Ellipsis, pixelated: EllipsisPixelated },
    note: { normal: FilePen, duotone: FilePenDuotone, pixelated: FilePenPixelated },
    projects: { normal: Folders, duotone: FoldersDuotone, fill: FoldersFill, pixelated: FoldersPixelated },
    proxy: { normal: Shield, duotone: ShieldDuotone, fill: ShieldFill, pixelated: ShieldPixelated },
    resize: { normal: UnfoldHorizontal, duotone: UnfoldHorizontalDuotone, pixelated: UnfoldHorizontalPixelated },
    s3: { normal: Cloud, duotone: CloudDuotone, fill: CloudFill, pixelated: CloudPixelated },
    search: { normal: Search, duotone: SearchDuotone, fill: SearchFill, pixelated: SearchPixelated },
    services: { normal: PanelTop, duotone: PanelTopDuotone, fill: PanelTopFill, pixelated: PanelTopPixelated },
    servers: { normal: Server, duotone: ServerDuotone, fill: ServerFill, pixelated: ServerPixelated },
    settings: { normal: Settings, duotone: SettingsDuotone, fill: SettingsFill, pixelated: SettingsPixelated },
    sidebar: { normal: PanelLeft, duotone: PanelLeftDuotone, fill: PanelLeftFill, pixelated: PanelLeftPixelated },
    sso: { normal: ShieldCheck, duotone: ShieldCheckDuotone, fill: ShieldCheckFill, pixelated: ShieldCheckPixelated },
    sort: { normal: ArrowUpDown, duotone: ArrowUpDownDuotone, pixelated: ArrowUpDownPixelated },
    system: { normal: Laptop, duotone: LaptopDuotone, fill: LaptopFill, pixelated: LaptopPixelated },
    tag: { normal: Tag, duotone: TagDuotone, fill: TagFill, pixelated: TagPixelated },
    unlock: { normal: LockOpen, duotone: LockOpenDuotone, fill: LockOpenFill, pixelated: LockOpenPixelated },
    user: { normal: CircleUser, duotone: CircleUserDuotone, fill: CircleUserFill, pixelated: CircleUserPixelated },
    up: { normal: ArrowUp, duotone: ArrowUpDuotone, pixelated: ArrowUpPixelated },
    volumes: { normal: Drive },
    warning: {
        normal: CircleAlert,
        duotone: CircleAlertDuotone,
        fill: CircleAlertFill,
        pixelated: CircleAlertPixelated,
    },

    // Statuses (ui/Status).
    missing: {
        normal: CircleQuestionMark,
        duotone: CircleQuestionMarkDuotone,
        fill: CircleQuestionMarkFill,
        pixelated: CircleQuestionMarkPixelated,
    },
    failed: { normal: CircleX, duotone: CircleXDuotone, fill: CircleXFill, pixelated: CircleXPixelated },
    caution: {
        normal: TriangleAlert,
        duotone: TriangleAlertDuotone,
        fill: TriangleAlertFill,
        pixelated: TriangleAlertPixelated,
    },
    expiring: { normal: ClockAlert, duotone: ClockAlertDuotone, pixelated: ClockAlertPixelated },
    unreachable: { normal: NoSignal },
    restart: { normal: RefreshCw, duotone: RefreshCwDuotone, pixelated: RefreshCwPixelated },
    update: { normal: CloudDownload, duotone: CloudDownloadDuotone, pixelated: CloudDownloadPixelated },
    deploy: { normal: CloudUpload, duotone: CloudUploadDuotone, pixelated: CloudUploadPixelated },
    history: { normal: HistoryIcon, duotone: HistoryDuotone, pixelated: HistoryPixelated },
    progress: { normal: CircleDot, duotone: CircleDotDuotone, fill: CircleDotFill, pixelated: CircleDotPixelated },
    done: { normal: CircleCheck, duotone: CircleCheckDuotone, fill: CircleCheckFill, pixelated: CircleCheckPixelated },
    stop: { normal: CircleStop, duotone: CircleStopDuotone, fill: CircleStopFill, pixelated: CircleStopPixelated },
    pause: { normal: Pause, duotone: PauseDuotone, fill: PauseFill, pixelated: PausePixelated },
    unknown: { normal: Minus, duotone: MinusDuotone, pixelated: MinusPixelated },

    // Work.
    download: { normal: ArrowDownToLine, duotone: ArrowDownToLineDuotone, pixelated: ArrowDownToLinePixelated },
    upload: { normal: ArrowUpFromLine, duotone: ArrowUpFromLineDuotone, pixelated: ArrowUpFromLinePixelated },
    rename: { normal: Pencil, duotone: PencilDuotone, fill: PencilFill, pixelated: PencilPixelated },
    folder: { normal: Folder, duotone: FolderDuotone, fill: FolderFill, pixelated: FolderPixelated },
    newFolder: { normal: FolderPlus, duotone: FolderPlusDuotone, fill: FolderPlusFill, pixelated: FolderPlusPixelated },
    file: { normal: FileIcon, duotone: FileDuotone, fill: FileFill, pixelated: FilePixelated },
    terminal: { normal: Terminal, duotone: TerminalDuotone, pixelated: TerminalPixelated },
    play: { normal: Play, duotone: PlayDuotone, fill: PlayFill, pixelated: PlayPixelated },
    serverCheck: { normal: ServerCog, duotone: ServerCogDuotone, pixelated: ServerCogPixelated },
    send: { normal: Send, duotone: SendDuotone, fill: SendFill, pixelated: SendPixelated },
    middlewares: {
        normal: SlidersHorizontal,
        duotone: SlidersHorizontalDuotone,
        pixelated: SlidersHorizontalPixelated,
    },

    // Only for a person to choose from: the hub itself never uses these.
    star: { normal: Star, duotone: StarDuotone, fill: StarFill, pixelated: StarPixelated },
    heart: { normal: Heart, duotone: HeartDuotone, fill: HeartFill, pixelated: HeartPixelated },
    mail: { normal: Mail, duotone: MailDuotone, fill: MailFill, pixelated: MailPixelated },
    camera: { normal: Camera, pixelated: CameraPixelated },
    zap: { normal: Zap, duotone: ZapDuotone, fill: ZapFill, pixelated: ZapPixelated },
    film: { normal: Film, duotone: FilmDuotone, fill: FilmFill, pixelated: FilmPixelated },
    cart: {
        normal: ShoppingCart,
        duotone: ShoppingCartDuotone,
        fill: ShoppingCartFill,
        pixelated: ShoppingCartPixelated,
    },
    printer: { normal: Printer, duotone: PrinterDuotone, fill: PrinterFill, pixelated: PrinterPixelated },
    library: { normal: Library, duotone: LibraryDuotone, fill: LibraryFill },
    map: { normal: MapIcon, duotone: MapDuotone, fill: MapFill, pixelated: MapPixelated },
    wallet: { normal: Wallet, duotone: WalletDuotone, fill: WalletFill, pixelated: WalletPixelated },
    tv: { normal: Tv, duotone: TvDuotone, fill: TvFill, pixelated: TvPixelated },
    gift: { normal: Gift, duotone: GiftDuotone, fill: GiftFill, pixelated: GiftPixelated },
    puzzle: { normal: Puzzle, duotone: PuzzleDuotone, fill: PuzzleFill },
    calendar: { normal: Calendar, duotone: CalendarDuotone, fill: CalendarFill, pixelated: CalendarPixelated },
    message: {
        normal: MessageCircle,
        duotone: MessageCircleDuotone,
        fill: MessageCircleFill,
        pixelated: MessageCirclePixelated,
    },
    users: { normal: Users, duotone: UsersDuotone, pixelated: UsersPixelated },
    flag: { normal: Flag, duotone: FlagDuotone, fill: FlagFill, pixelated: FlagPixelated },
    chart: { normal: ChartLine, duotone: ChartLineDuotone, pixelated: ChartLinePixelated },
    inbox: { normal: Inbox, duotone: InboxDuotone, fill: InboxFill, pixelated: InboxPixelated },
    phone: { normal: Phone, duotone: PhoneDuotone, fill: PhoneFill, pixelated: PhonePixelated },
    video: { normal: Video, duotone: VideoDuotone, fill: VideoFill, pixelated: VideoPixelated },
    compass: { normal: Compass, duotone: CompassDuotone, fill: CompassFill, pixelated: CompassPixelated },
    truck: { normal: Truck, duotone: TruckDuotone, fill: TruckFill, pixelated: TruckPixelated },
    mic: { normal: Mic, duotone: MicDuotone, pixelated: MicPixelated },
} satisfies Record<string, Partial<Record<Style, IconComponent>> & { normal: IconComponent }>;

export type IconName = keyof typeof icons;

/** Whether the hub has an icon of that name, for one a person or a label chose. */
export const isIconName = (name: string): name is IconName => Object.hasOwn(icons, name);

function subscribe(onChange: () => void): () => void {
    window.addEventListener(appearanceEvent, onChange);
    return () => window.removeEventListener(appearanceEvent, onChange);
}

/** Sizes are given in pixels and drawn in rem, so an icon grows with the text beside it. */
const inRem = (size: number) => `${size / 16}rem`;

const currentStyle = () => (document.documentElement.dataset.icons ?? 'normal') as Style;

export default function Icon({ name, size = 16, className }: { name: IconName; size?: number; className?: string }) {
    const style = useSyncExternalStore(subscribe, currentStyle, () => 'normal' as Style);
    const variants: Partial<Record<Style, IconComponent>> = icons[name];
    const Glyph = variants[style] ?? icons[name].normal;

    return (
        <span
            aria-hidden
            className={`rune-icon inline-flex shrink-0 ${className ?? ''}`}
            style={{ '--icon': inRem(size) } as CSSProperties}
        >
            <Glyph size={size} />
        </span>
    );
}

type Brands = Record<string, { label: string; viewBox: string; markup: string }>;

let brands: Brands | null = null;
let loadingBrands = false;
const waitingForBrands = new Set<() => void>();

function subscribeToBrands(onChange: () => void): () => void {
    waitingForBrands.add(onChange);
    if (!brands && !loadingBrands) {
        loadingBrands = true;
        import('@/components/ui/brands')
            .then((module) => {
                brands = module.brands;
                waitingForBrands.forEach((tell) => tell());
            })
            // The plain icons stay, and the next logo to appear asks again.
            .catch(() => undefined)
            .finally(() => (loadingBrands = false));
    }
    return () => void waitingForBrands.delete(onChange);
}

/** Every logo with its name, or null until they are loaded. The first caller loads them. */
export const useBrands = () =>
    useSyncExternalStore(
        subscribeToBrands,
        () => brands,
        () => null,
    );

/** A product's own logo in its colours, or `otherwise` while the logos load and for a product without one. */
export function Logo({
    name,
    size = 16,
    className,
    otherwise,
}: {
    name: string;
    size?: number;
    className?: string;
    otherwise: ReactNode;
}) {
    const id = useId().replaceAll(/\W/g, '');
    const known = useBrands();
    // Not `known[name]`: a name comes from a label somebody wrote, and may be "constructor".
    const brand = known && Object.hasOwn(known, name) ? known[name] : undefined;
    if (!brand) return otherwise;

    return (
        <svg
            aria-hidden
            width={inRem(size)}
            height={inRem(size)}
            viewBox={brand.viewBox}
            className={`shrink-0 ${className ?? ''}`}
            // Bundled markup from the icon package, never user input.
            dangerouslySetInnerHTML={{ __html: brand.markup.replaceAll('ID-', `${id}-`) }}
        />
    );
}

/** Products without a logo in the set, drawn with the closest plain icon instead. */
const brandless: Record<string, IconName> = { t3code: 'ai', garage: 's3' };

/** A product's own logo (Grafana, PostgreSQL…), falling back to a plain icon. */
export function BrandIcon({
    name,
    fallback,
    size,
    className,
}: {
    name: string;
    fallback?: IconName;
    size?: number;
    className?: string;
}) {
    const plain = fallback ?? (Object.hasOwn(brandless, name) ? brandless[name] : 'apps');

    return (
        <Logo
            name={name}
            size={size}
            className={className}
            otherwise={<Icon name={plain} size={size} className={className} />}
        />
    );
}
