import { Form, Link } from '@inertiajs/react';

import Field from '@/components/Field';
import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { Project } from '@/types';

export default function ProjectsIndex({ projects }: { projects: Project[] }) {
    return (
        <AppLayout title="Projects">
            <div className="grid gap-6 md:grid-cols-[2fr_1fr]">
                <div className="space-y-2">
                    {projects.length === 0 && (
                        <p className="text-sm text-zinc-500">
                            No projects yet. A project groups the services of one app.
                        </p>
                    )}
                    {projects.map((project) => (
                        <Link
                            key={project.uuid}
                            href={`/projects/${project.uuid}`}
                            className="card flex items-center gap-3 hover:border-emerald-700"
                        >
                            <span className="font-medium">{project.name}</span>
                            <span className="flex gap-1">
                                {project.services?.map((service) => (
                                    <StatusDot key={service.uuid} status={service.status} />
                                ))}
                            </span>
                            <span className="ml-auto text-xs text-zinc-500">
                                {project.services?.length ?? 0} service{project.services?.length === 1 ? '' : 's'}
                            </span>
                        </Link>
                    ))}
                </div>

                <Form action="/projects" method="post" className="card space-y-3" resetOnSuccess>
                    {({ errors, processing }) => (
                        <>
                            <h2 className="font-medium">New project</h2>
                            <Field label="Name" name="name" placeholder="Home lab" error={errors.name} />
                            <button className="btn w-full" disabled={processing}>
                                Create
                            </button>
                        </>
                    )}
                </Form>
            </div>
        </AppLayout>
    );
}
