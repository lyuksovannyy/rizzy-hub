import ColorPicker from '@/components/ui/ColorPicker';
import type { IconFallback } from '@/components/ui/EntityIcon';
import IconPicker from '@/components/ui/IconPicker';
import type { Look } from '@/types/look';

export const sameLook = (a: Look, b: Look) => a.icon === b.icon && a.color === b.color;

/** The icon and colour of a project, a service or a server, sent as `icon` and `color`. */
export default function LookFields({
    look,
    onChange,
    fallback,
    errors,
}: {
    look: Look;
    onChange: (look: Look) => void;
    /** What it is drawn with while no icon is chosen. */
    fallback: IconFallback;
    errors: Record<string, string>;
}) {
    return (
        <>
            <IconPicker
                name="icon"
                value={look.icon ?? ''}
                onChange={(icon) => onChange({ ...look, icon: icon || null })}
                fallback={fallback}
                color={look.color}
                error={errors.icon}
            />
            <ColorPicker
                name="color"
                value={look.color}
                onChange={(color) => onChange({ ...look, color })}
                error={errors.color}
            />
        </>
    );
}
