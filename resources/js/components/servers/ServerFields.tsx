import Field from '@/components/Field';
import SelectField from '@/components/ui/SelectField';

interface Values {
    name: string;
    host: string;
    username: string;
    port: number;
    runtime: 'podman' | 'docker';
    local: boolean;
}

/** How the hub reaches a server: the same fields when adding one and when repointing it. */
export default function ServerFields({ server, errors }: { server?: Values; errors: Record<string, string> }) {
    return (
        <>
            <Field
                label="Name"
                name="name"
                placeholder="nas"
                maxLength={100}
                defaultValue={server?.name}
                error={errors.name}
            />
            <Field
                label="Real address"
                name="host"
                placeholder="192.168.1.20 or 203.0.113.9"
                defaultValue={server?.host}
                error={errors.host}
            />
            <div className="grid gap-3 sm:grid-cols-2">
                <Field
                    label="SSH user, not root"
                    name="username"
                    autoComplete="off"
                    placeholder="rizzy"
                    defaultValue={server?.username}
                    error={errors.username}
                />
                <Field
                    label="SSH port (optional)"
                    name="port"
                    type="number"
                    min={1}
                    max={65535}
                    placeholder="22"
                    defaultValue={server?.port}
                    error={errors.port}
                />
            </div>
            <SelectField
                label="Container runtime"
                name="runtime"
                defaultValue={server?.runtime ?? 'podman'}
                disabled={server?.local}
                options={[
                    { value: 'podman', label: 'Podman (rootless)' },
                    { value: 'docker', label: 'Docker' },
                ]}
                error={errors.runtime}
                hint={
                    server?.local
                        ? "The hub's own machine always runs Podman."
                        : 'Podman runs everything as the SSH user, without root. With Docker that user controls the whole machine, and the proxy and one-click S3 are not available.'
                }
            />
        </>
    );
}
