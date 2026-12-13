import { useSyncExternalStore } from 'react';
import {
    Archive,
    ArchiveDuotone,
    ArchiveFill,
    ArchivePixelated,
    ArrowUpDown,
    ArrowUpDownDuotone,
    ArrowUpDownPixelated,
    Box,
    BoxDuotone,
    BoxFill,
    BoxPixelated,
    Check,
    CheckDuotone,
    CheckPixelated,
    ChevronDown,
    ChevronDownDuotone,
    ChevronDownPixelated,
    CircleAlert,
    CircleAlertDuotone,
    CircleAlertFill,
    CircleAlertPixelated,
    Cloud,
    CloudDuotone,
    CloudFill,
    CloudPixelated,
    Code,
    CodeDuotone,
    CodePixelated,
    Folders,
    FoldersDuotone,
    FoldersFill,
    FoldersPixelated,
    GitBranch,
    GitBranchDuotone,
    GitBranchFill,
    GitBranchPixelated,
    Globe,
    GlobeDuotone,
    GlobePixelated,
    GripHorizontal,
    GripHorizontalDuotone,
    GripHorizontalPixelated,
    House,
    HouseDuotone,
    HouseFill,
    HousePixelated,
    Laptop,
    LaptopDuotone,
    LaptopFill,
    LaptopPixelated,
    LayoutGrid,
    LayoutGridDuotone,
    LayoutGridFill,
    LayoutGridPixelated,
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
    Wifi,
    WifiDuotone,
    WifiPixelated,
    X,
    XDuotone,
    XPixelated,
} from 'runeicons-react';
import type { IconComponent } from 'runeicons-react';

import { appearanceEvent } from '@/lib/appearance';

type Style = 'normal' | 'duotone' | 'fill' | 'pixelated';

/**
 * The only file that imports an icon set. Pages ask for icons by name, so switching
 * sets later means remapping this table and nothing else. A style an icon lacks falls
 * back to its normal outline.
 */
const icons = {
    add: { normal: Plus, duotone: PlusDuotone, pixelated: PlusPixelated },
    ai: { normal: Sparkles, duotone: SparklesDuotone, fill: SparklesFill, pixelated: SparklesPixelated },
    backups: { normal: Archive, duotone: ArchiveDuotone, fill: ArchiveFill, pixelated: ArchivePixelated },
    check: { normal: Check, duotone: CheckDuotone, pixelated: CheckPixelated },
    chevron: { normal: ChevronDown, duotone: ChevronDownDuotone, pixelated: ChevronDownPixelated },
    close: { normal: X, duotone: XDuotone, pixelated: XPixelated },
    code: { normal: Code, duotone: CodeDuotone, pixelated: CodePixelated },
    containers: { normal: Box, duotone: BoxDuotone, fill: BoxFill, pixelated: BoxPixelated },
    dark: { normal: Moon, duotone: MoonDuotone, fill: MoonFill, pixelated: MoonPixelated },
    delete: { normal: Trash2, duotone: Trash2Duotone, fill: Trash2Fill, pixelated: Trash2Pixelated },
    domains: { normal: Globe, duotone: GlobeDuotone, pixelated: GlobePixelated },
    git: { normal: GitBranch, duotone: GitBranchDuotone, fill: GitBranchFill, pixelated: GitBranchPixelated },
    grid: { normal: LayoutGrid, duotone: LayoutGridDuotone, fill: LayoutGridFill, pixelated: LayoutGridPixelated },
    home: { normal: House, duotone: HouseDuotone, fill: HouseFill, pixelated: HousePixelated },
    light: { normal: Sun, duotone: SunDuotone, fill: SunFill, pixelated: SunPixelated },
    lock: { normal: Lock, duotone: LockDuotone, fill: LockFill, pixelated: LockPixelated },
    localDns: { normal: Wifi, duotone: WifiDuotone, pixelated: WifiPixelated },
    logout: { normal: LogOut, duotone: LogOutDuotone, pixelated: LogOutPixelated },
    menu: { normal: Menu, duotone: MenuDuotone, pixelated: MenuPixelated },
    more: { normal: GripHorizontal, duotone: GripHorizontalDuotone, pixelated: GripHorizontalPixelated },
    projects: { normal: Folders, duotone: FoldersDuotone, fill: FoldersFill, pixelated: FoldersPixelated },
    proxy: { normal: Shield, duotone: ShieldDuotone, fill: ShieldFill, pixelated: ShieldPixelated },
    s3: { normal: Cloud, duotone: CloudDuotone, fill: CloudFill, pixelated: CloudPixelated },
    search: { normal: Search, duotone: SearchDuotone, fill: SearchFill, pixelated: SearchPixelated },
    servers: { normal: Server, duotone: ServerDuotone, fill: ServerFill, pixelated: ServerPixelated },
    settings: { normal: Settings, duotone: SettingsDuotone, fill: SettingsFill, pixelated: SettingsPixelated },
    sort: { normal: ArrowUpDown, duotone: ArrowUpDownDuotone, pixelated: ArrowUpDownPixelated },
    system: { normal: Laptop, duotone: LaptopDuotone, fill: LaptopFill, pixelated: LaptopPixelated },
    tag: { normal: Tag, duotone: TagDuotone, fill: TagFill, pixelated: TagPixelated },
    unlock: { normal: LockOpen, duotone: LockOpenDuotone, fill: LockOpenFill, pixelated: LockOpenPixelated },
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

const currentStyle = () => (document.documentElement.dataset.icons ?? 'normal') as Style;

export default function Icon({ name, size = 16, className }: { name: IconName; size?: number; className?: string }) {
    const style = useSyncExternalStore(subscribe, currentStyle, () => 'normal' as Style);
    const variants: Partial<Record<Style, IconComponent>> = icons[name];
    const Glyph = variants[style] ?? icons[name].normal;

    return (
        <span aria-hidden className={`rune-icon inline-flex shrink-0 ${className ?? ''}`}>
            <Glyph size={size} />
        </span>
    );
}
