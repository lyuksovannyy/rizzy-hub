import {
    Archive,
    Box,
    Check,
    ChevronDown,
    CircleAlert,
    Cloud,
    Code,
    GripHorizontal,
    Folders,
    GitBranch,
    Globe,
    House,
    LayoutGrid,
    Lock,
    LockOpen,
    LogOut,
    Menu,
    Laptop,
    Moon,
    Plus,
    Search,
    Server,
    Settings,
    Shield,
    Sparkles,
    Sun,
    Tag,
    Trash2,
    ArrowUpDown,
    Wifi,
    X,
} from 'runeicons-react';
import type { IconComponent } from 'runeicons-react';

/**
 * The only file that imports an icon set. Pages ask for icons by name, so switching
 * sets later means remapping this table and nothing else.
 */
const icons = {
    add: Plus,
    ai: Sparkles,
    backups: Archive,
    check: Check,
    chevron: ChevronDown,
    close: X,
    code: Code,
    containers: Box,
    dark: Moon,
    delete: Trash2,
    domains: Globe,
    git: GitBranch,
    grid: LayoutGrid,
    home: House,
    light: Sun,
    lock: Lock,
    localDns: Wifi,
    logout: LogOut,
    menu: Menu,
    more: GripHorizontal,
    projects: Folders,
    proxy: Shield,
    s3: Cloud,
    search: Search,
    servers: Server,
    settings: Settings,
    sort: ArrowUpDown,
    system: Laptop,
    tag: Tag,
    unlock: LockOpen,
    warning: CircleAlert,
} satisfies Record<string, IconComponent>;

export type IconName = keyof typeof icons;

export default function Icon({ name, size = 16, className }: { name: IconName; size?: number; className?: string }) {
    const Glyph = icons[name];

    return (
        <span aria-hidden className={`inline-flex shrink-0 ${className ?? ''}`}>
            <Glyph size={size} />
        </span>
    );
}
