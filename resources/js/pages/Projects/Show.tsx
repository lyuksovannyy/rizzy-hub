import { Form, Link, router } from '@inertiajs/react';

import Field from '@/components/Field';
import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { Project, ProjectService, Server } from '@/types';

const example = `services:
  web:
    image: docker.io/library/nginx:1.27
    ports:
      - "8080:80"
    volumes:
      - site:/usr/share/nginx/html
volumes:
  site:
`;

export default function ProjectShow({
    project,
    services,
    servers,
}: {
    project: Project;
    services: ProjectService[];
    servers: Server[];
}) {
    return (
        <AppLayout title={project.name}>
            <div className="flex items-center gap-3">
                <Link href="/projects" className="text-sm text-zinc-400 hover:text-white">
                    ← Projects
                </Link>
                <h1 className="text-xl font-semibold">{project.name}</h1>
                <button
                    className="btn-ghost ml-auto"
                    onClick={() =>
                        window.confirm(`Delete the project ${project.name}?`) &&
                        router.delete(`/projects/${project.id}`)
                    }
                >
                    Delete project
                </button>
            </div>

            <div className="grid gap-6 md:grid-cols-[3fr_2fr]">
                <div className="space-y-2">
                    {services.length === 0 && <p className="text-sm text-zinc-500">No services yet.</p>}
                    {services.map((service) => (
                        <Link
                            key={service.id}
                            href={`/services/${service.id}`}
                            className="card flex items-center gap-3 hover:border-emerald-700"
                        >
                            <StatusDot status={service.status} />
                            <span className="font-medium">{service.name}</span>
                            <span className="font-mono text-xs text-zinc-500">{service.app_name}</span>
                            <span className="ml-auto text-xs text-zinc-500">
                                {service.server?.name ?? 'this machine'} · {service.status}
                            </span>
                        </Link>
                    ))}
                </div>

                <Form
                    action={`/projects/${project.id}/services`}
                    method="post"
                    className="card space-y-3"
                    resetOnSuccess
                >
                    {({ errors, processing }) => (
                        <>
                            <h2 className="font-medium">Add a service</h2>
                            <Field label="Name" name="name" placeholder="Blog" error={errors.name} />
                            <label className="block">
                                <span className="label">Server</span>
                                <select name="server" className="input" defaultValue="local">
                                    <option value="local">This machine</option>
                                    {servers.map((server) => (
                                        <option key={server.id} value={server.id}>
                                            {server.name} ({server.status})
                                        </option>
                                    ))}
                                </select>
                                {errors.server && <p className="error">{errors.server}</p>}
                            </label>
                            <label className="block">
                                <span className="label">Compose file</span>
                                <textarea
                                    name="compose"
                                    rows={12}
                                    className="input font-mono text-xs"
                                    defaultValue={example}
                                    spellCheck={false}
                                />
                                {errors.compose && <p className="error whitespace-pre-line">{errors.compose}</p>}
                            </label>
                            <label className="block">
                                <span className="label">Environment (KEY=value per line, fills ${'{VAR}'})</span>
                                <textarea
                                    name="env"
                                    rows={3}
                                    className="input font-mono text-xs"
                                    spellCheck={false}
                                    placeholder="DB_PASSWORD=change-me"
                                />
                                {errors.env && <p className="error">{errors.env}</p>}
                            </label>
                            <p className="text-xs text-zinc-500">
                                Deployed with Podman only, one container per Compose service on a network of its own.
                                Images only: <code>build</code> isn&apos;t supported yet.
                            </p>
                            <button className="btn w-full" disabled={processing}>
                                Add service
                            </button>
                        </>
                    )}
                </Form>
            </div>
        </AppLayout>
    );
}
