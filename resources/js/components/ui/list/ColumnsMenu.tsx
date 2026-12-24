import Icon from '@/components/ui/Icon';
import Menu, { MenuCheck, MenuChoice, MenuHeading, MenuItem, MenuSeparator } from '@/components/ui/Menu';
import type { Column, View } from '@/components/ui/list/types';
import { cn } from '@/lib/utils';

const viewLabels: Record<View, string> = { table: 'Table', rows: 'Rows', cards: 'Cards' };

/** What the menu needs, wherever its button stands. */
export interface ColumnChoice<T> {
    columns: Column<T>[];
    isShown: (column: Column<T>) => boolean;
    /** Hidden for now, because the group's name already says it. */
    repeated: (column: Column<T>) => boolean;
    /** Moved to the row's details for now, because the table is too narrow. */
    tucked: (column: Column<T>) => boolean;
    onShow: (column: Column<T>, shown: boolean) => void;
    customised: boolean;
    onReset: () => void;
    views: View[];
    view: View;
    onView: (view: View) => void;
}

/** Which columns a list shows and, when it has several, in which form. */
export default function ColumnsMenu<T>({
    columns,
    isShown,
    repeated,
    tucked,
    onShow,
    customised,
    onReset,
    views,
    view,
    onView,
    corner = false,
    compact = false,
}: ColumnChoice<T> & {
    /** A bare icon in the table's top corner, for a list too short to have a toolbar. */
    corner?: boolean;
    compact?: boolean;
}) {
    const hint = (column: Column<T>) => {
        if (column.visibility === 'required') return 'Always shown';
        if (repeated(column)) return 'In the group name';
        return tucked(column) ? "No room, see the row's details" : undefined;
    };

    return (
        <Menu
            label={views.length > 1 ? 'Columns and view' : 'Columns'}
            align={corner ? 'end' : 'start'}
            className={corner ? 'font-normal' : compact ? 'min-w-11 px-3' : undefined}
            trigger={
                <>
                    <Icon name="columns" size={corner ? 14 : undefined} />
                    {!corner && <span className={cn(compact && 'sr-only')}>Columns</span>}
                </>
            }
            plain={corner}
        >
            {() => (
                <>
                    {views.length > 1 && (
                        <>
                            <MenuChoice
                                label="View"
                                value={view}
                                options={views.map((value) => ({ value, label: viewLabels[value] }))}
                                onChange={onView}
                            />
                            <MenuSeparator />
                        </>
                    )}
                    <MenuHeading>Columns</MenuHeading>
                    {columns.map((column) => (
                        <MenuCheck
                            key={column.id}
                            checked={isShown(column)}
                            disabled={column.visibility === 'required' || repeated(column)}
                            hint={hint(column)}
                            onChange={(shown) => onShow(column, shown)}
                        >
                            {column.label}
                        </MenuCheck>
                    ))}
                    <MenuSeparator />
                    <MenuItem disabled={!customised} onSelect={onReset}>
                        Reset columns
                    </MenuItem>
                </>
            )}
        </Menu>
    );
}
