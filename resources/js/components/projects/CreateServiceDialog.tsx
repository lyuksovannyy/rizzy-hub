import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import GitSourceFields from '@/components/GitSourceFields';
import { THIS_MACHINE } from '@/components/servers/MachineName';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';
import { useLast } from '@/lib/last';
import type { GitProvider } from '@/types';

export type ServiceSource = 'compose' | 'git';

export default function CreateServiceDialog({
    project,
    source,
    servers,
    gitProviders,
    onClose,
}: {
    project: string;
    /** Open while set. */
    source: ServiceSource | null;
    servers: { uuid: string; name: string }[];
    gitProviders: Pick<GitProvider, 'uuid' | 'name'>[];
    onClose: () => void;
}) {
    const shown = useLast(source);

    return (
        <Dialog
            open={source !== null}
            onClose={onClose}
            title={shown === 'git' ? 'Create service from a Git repository' : 'Create service from a Compose file'}
            description="Nothing runs until you deploy. Variables, domains and a database are added on the service page."
            wide
        >
            {shown && (
                <Form key={shown} action={`/projects/${project}/services`} method="post" className="space-y-3">
                    {({ errors, processing }) => (
                        <>
                            <div className={servers.length > 0 ? 'grid gap-3 sm:grid-cols-2' : undefined}>
                                <Field label="Name" name="name" placeholder="Blog" maxLength={60} error={errors.name} />
                                {servers.length > 0 ? (
                                    <SelectField
                                        label="Runs on"
                                        name="server"
                                        defaultValue="local"
                                        options={[
                                            { value: 'local', label: THIS_MACHINE },
                                            ...servers.map(({ uuid, name }) => ({ value: uuid, label: name })),
                                        ]}
                                        error={errors.server}
                                    />
                                ) : (
                                    <input type="hidden" name="server" value="local" />
                                )}
                            </div>
                            {shown === 'git' ? (
                                <GitSourceFields providers={gitProviders} errors={errors} />
                            ) : (
                                <div>
                                    <span className="label">Compose file</span>
                                    <CodeEditor
                                        name="compose"
                                        label="Compose file"
                                        language="yaml"
                                        rows={14}
                                        placeholder={
                                            'services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports:\n      - "8080:80"'
                                        }
                                    />
                                    {errors.compose && (
                                        <p role="alert" className="error whitespace-pre-line">
                                            {errors.compose}
                                        </p>
                                    )}
                                </div>
                            )}
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={onClose}>
                                    Cancel
                                </Button>
                                <Button disabled={processing}>{processing ? 'Creating…' : 'Create service'}</Button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </Dialog>
    );
}
