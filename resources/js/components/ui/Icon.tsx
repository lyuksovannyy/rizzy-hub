import { useSyncExternalStore } from 'react';
import type { CSSProperties } from 'react';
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
} from 'runeicons-react';

import { brands } from '@/components/ui/brands';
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
} satisfies Record<string, Partial<Record<Style, IconComponent>> & { normal: IconComponent }>;

export type IconName = keyof typeof icons;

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

/** Products without a logo in the set, drawn with the closest plain icon instead. */
const brandless: Record<string, IconName> = { t3code: 'ai', garage: 's3' };

/**
 * A product's own logo (Grafana, PostgreSQL…), in its colours, falling back to a plain icon.
 * Every logo has the same id prefix per page, so draw one per brand per screen region.
 */
export function BrandIcon({
    name,
    fallback,
    size = 16,
    className,
}: {
    name: string;
    fallback?: IconName;
    size?: number;
    className?: string;
}) {
    const brand = (brands as Record<string, { viewBox: string; markup: string }>)[name];
    if (!brand) {
        return <Icon name={fallback ?? brandless[name] ?? 'apps'} size={size} className={className} />;
    }

    return (
        <svg
            aria-hidden
            width={inRem(size)}
            height={inRem(size)}
            viewBox={brand.viewBox}
            className={`shrink-0 ${className ?? ''}`}
            // Bundled CC0 markup from the icon package, never user input.
            dangerouslySetInnerHTML={{ __html: brand.markup }}
        />
    );
}
