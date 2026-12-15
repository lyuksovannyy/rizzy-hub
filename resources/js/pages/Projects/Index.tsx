import { Form, Link, router } from '@inertiajs/react';
import type { CSSProperties } from 'react';
import { useMemo, useState } from 'react';

import StatusDot from '@/components/StatusDot';
import { TagBadge } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import Icon from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Field from '@/components/Field';
import AppLayout from '@/layouts/AppLayout';
import { timeAgo } from '@/lib/time';
import type { Project } from '@/types';
import { confirm } from '@/lib/confirm';
import Pagination, { usePagination } from '@/components/ui/Pagination';

type Sort = 'newest' | 'oldest' | 'name' | 'services';

const sorts: Record<Sort, { label: string; compare: (a: Project, b: Project) => number }> = {
    newest: { label: 'Newest first', compare: (a, b) => b.created_at.localeCompare(a.created_at) },
    oldest: { label: 'Oldest first', compare: (a, b) => a.created_at.localeCompare(b.created_at) },
    name: { label: 'Name', compare: (a, b) => a.name.localeCompare(b.name) },
    services: {
        label: 'Most services',
        compare: (a, b) => (b.services?.length ?? 0) - (a.services?.length ?? 0),
    },
};

export default function ProjectsIndex({ projects }: { projects: Project[] }) {
    const [query, setQuery] = useState('');
    const [tags, setTags] = useState<string[]>([]);
    const [sort, setSort] = useState<Sort>('newest');
    const [editing, setEditing] = useState<Project | 'new' | null>(null);

    const allTags = useMemo(
        () => [...new Set(projects.flatMap((p) => p.tags))].sort((a, b) => a.localeCompare(b)),
        [projects],
    );
    const shown = useMemo(() => {
        const needle = query.trim().toLowerCase();
        return projects
            .filter((p) => needle === '' || p.name.toLowerCase().includes(needle))
            .filter((p) => tags.every((tag) => p.tags.includes(tag)))
            .sort(sorts[sort].compare);
    }, [projects, query, tags, sort]);
    const page = usePagination(shown, 'projects');

    const toggleTag = (tag: string) =>
        setTags((current) => (current.includes(tag) ? current.filter((t) => t !== tag) : [...current, tag]));

    return (
        <AppLayout title="Projects">
            <PageHeader
                icon="projects"
                title="Projects"
                description="Each project groups the services and databases of one app."
                actions={
                    <Button icon="add" onClick={() => setEditing('new')}>
                        Create project
                    </Button>
                }
            />

            {projects.length === 0 ? (
                <EmptyState icon="projects" title="No projects yet">
                    Create one to deploy a Compose file, install an app or add a database.
                </EmptyState>
            ) : (
                <>
                    <div className="flex flex-wrap items-center gap-2">
                        <label className="relative min-w-60 flex-1">
                            <span className="sr-only">Filter projects</span>
                            <input
                                className="input pr-9"
                                placeholder="Filter projects…"
                                value={query}
                                onChange={(event) => setQuery(event.target.value)}
                            />
                            <Icon name="search" className="absolute top-1/2 right-3 -translate-y-1/2 text-fg-subtle" />
                        </label>
                        {allTags.length > 0 && (
                            <Menu
                                label="Filter by tag"
                                trigger={
                                    <span className="flex items-center gap-2 text-sm">
                                        <Icon name="tag" />
                                        Tags{tags.length > 0 && ` · ${tags.length}`}
                                    </span>
                                }
                            >
                                {() => (
                                    <div className="flex max-w-64 flex-wrap gap-1.5 p-1">
                                        {allTags.map((tag) => (
                                            <TagBadge
                                                key={tag}
                                                name={tag}
                                                active={tags.includes(tag)}
                                                onClick={() => toggleTag(tag)}
                                            />
                                        ))}
                                        {tags.length > 0 && (
                                            <button
                                                type="button"
                                                onClick={() => setTags([])}
                                                className="tap w-full pt-1 text-left text-xs text-fg-muted hover:text-fg"
                                            >
                                                Clear
                                            </button>
                                        )}
                                    </div>
                                )}
                            </Menu>
                        )}
                        <label className="flex items-center gap-2">
                            <Icon name="sort" className="text-fg-subtle" />
                            <span className="sr-only">Sort</span>
                            <select
                                className="input w-auto"
                                value={sort}
                                onChange={(event) => setSort(event.target.value as Sort)}
                            >
                                {Object.entries(sorts).map(([key, { label }]) => (
                                    <option key={key} value={key}>
                                        {label}
                                    </option>
                                ))}
                            </select>
                        </label>
                    </div>

                    {shown.length === 0 ? (
                        <EmptyState icon="search" title="No project matches">
                            Change the filter or clear the selected tags.
                        </EmptyState>
                    ) : (
                        <>
                            <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                                {page.items.map((project, index) => (
                                    <ProjectCard
                                        key={project.uuid}
                                        project={project}
                                        delay={Math.min(index, 8) * 30}
                                        onEdit={() => setEditing(project)}
                                    />
                                ))}
                            </div>
                            <Pagination state={page} label="Projects" />
                        </>
                    )}
                </>
            )}

            <ProjectDialog project={editing} onClose={() => setEditing(null)} />
        </AppLayout>
    );
}

function ProjectCard({ project, delay, onEdit }: { project: Project; delay: number; onEdit: () => void }) {
    const count = project.services?.length ?? 0;
    const failed = project.services?.filter((service) => service.status === 'failed').length ?? 0;

    return (
        <article
            className="card card-interactive relative flex min-h-40 flex-col gap-3 p-5"
            style={{ animationDelay: `${delay}ms` } as CSSProperties}
        >
            <div className="flex items-start gap-2">
                <Icon name="projects" className="mt-0.5 text-fg-muted" />
                <h2 className="line-clamp-2 min-w-0 flex-1 font-medium" title={project.name}>
                    {/* The link covers the whole card; the menu sits above it. */}
                    <Link href={`/projects/${project.uuid}`} className="after:absolute after:inset-0">
                        {project.name}
                    </Link>
                </h2>
                <div className="relative z-10">
                    <Menu label={`Actions for ${project.name}`}>
                        {(close) => (
                            <>
                                <MenuItem
                                    icon="settings"
                                    onSelect={() => {
                                        close();
                                        onEdit();
                                    }}
                                >
                                    Edit name and tags
                                </MenuItem>
                                <MenuItem
                                    icon="delete"
                                    danger
                                    onSelect={() => {
                                        close();
                                        void confirm(`Delete the project ${project.name}?`, { action: 'Delete' }).then(
                                            (yes) => yes && router.delete(`/projects/${project.uuid}`),
                                        );
                                    }}
                                >
                                    Delete
                                </MenuItem>
                            </>
                        )}
                    </Menu>
                </div>
            </div>
            {project.tags.length > 0 && (
                <div className="flex flex-wrap gap-1.5">
                    {project.tags.map((tag) => (
                        <TagBadge key={tag} name={tag} />
                    ))}
                </div>
            )}
            <div className="mt-auto flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-fg-subtle">
                <span className="whitespace-nowrap" title={new Date(project.created_at).toLocaleString()}>
                    Created {timeAgo(project.created_at)}
                </span>
                <span className="ml-auto flex min-w-0 flex-wrap gap-1">
                    {project.services?.map((service) => (
                        <StatusDot key={service.uuid} status={service.status} />
                    ))}
                </span>
                <span className="font-medium whitespace-nowrap text-fg">
                    {count} service{count === 1 ? '' : 's'}
                    {failed > 0 && <span className="text-danger"> · {failed} failed</span>}
                </span>
            </div>
        </article>
    );
}

function ProjectDialog({ project, onClose }: { project: Project | 'new' | null; onClose: () => void }) {
    const existing = project !== null && project !== 'new' ? project : null;

    return (
        <Dialog open={project !== null} onClose={onClose} title={existing ? 'Edit project' : 'Create project'}>
            <Form
                key={existing?.uuid ?? 'new'}
                action={existing ? `/projects/${existing.uuid}` : '/projects'}
                method={existing ? 'put' : 'post'}
                onSuccess={onClose}
                className="space-y-3"
            >
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Name"
                            name="name"
                            defaultValue={existing?.name}
                            placeholder="Home lab"
                            maxLength={100}
                            error={errors.name}
                        />
                        <Field
                            label="Tags, comma separated"
                            name="tags"
                            defaultValue={existing?.tags.join(', ')}
                            placeholder="infra, storage"
                            maxLength={300}
                            error={errors.tags}
                        />
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{existing ? 'Save' : 'Create'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
