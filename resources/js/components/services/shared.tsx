import Icon from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import type { Volume } from '@/types';

/** Asked wherever a service can be stopped. */
export const stopQuestion = (name: string) =>
    `Stop ${name}? Its containers are kept, and it answers nobody until you deploy it again.`;

export interface StackInfo {
    volumes: Volume[];
    warnings: string[];
    error: string | null;
    /** Compose services that aren't databases: where a connection URL can go. */
    apps: string[];
}

export interface DraftAnswer {
    compose: string;
    env: string;
    service: string;
    url_variable: string | null;
    engine: string;
    error: string | null;
}

export type Draft = DraftAnswer & { revision: number };

const engines = [
    { key: 'postgres', label: 'PostgreSQL 18' },
    { key: 'mariadb', label: 'MariaDB 11.8' },
    { key: 'mysql', label: 'MySQL 8.4' },
    { key: 'mongodb', label: 'MongoDB 8.0' },
];

export function AddDatabaseMenu({
    git,
    busy,
    apps,
    wireInto,
    onWireInto,
    onPick,
}: {
    git: boolean;
    busy: string | null;
    apps: string[];
    wireInto: string;
    onWireInto: (app: string) => void;
    onPick: (engine: string) => void;
}) {
    if (git) {
        return (
            <span className="text-xs text-fg-subtle" title="The file comes from the repository">
                Add databases in the repository&apos;s Compose file
            </span>
        );
    }

    return (
        <div className="flex flex-wrap items-center gap-2">
            {apps.length > 1 && (
                <label className="flex items-center gap-2 text-xs text-fg-muted">
                    Connect to
                    <select
                        className="input w-auto py-1 text-xs"
                        value={wireInto}
                        onChange={(e) => onWireInto(e.target.value)}
                    >
                        {apps.map((app) => (
                            <option key={app} value={app}>
                                {app}
                            </option>
                        ))}
                    </select>
                </label>
            )}
            <Menu
                label="Add a database"
                trigger={
                    <span className="flex items-center gap-2 text-sm">
                        <Icon name="add" />
                        {busy ? 'Adding…' : 'Add database'}
                        <Icon name="chevron" size={14} />
                    </span>
                }
            >
                {(close) =>
                    engines.map((engine) => (
                        <MenuItem
                            key={engine.key}
                            icon="backups"
                            onSelect={() => {
                                close();
                                onPick(engine.key);
                            }}
                        >
                            {engine.label}
                        </MenuItem>
                    ))
                }
            </Menu>
        </div>
    );
}
