import { memo } from 'react';
import { Handle, Position, type NodeProps } from '@xyflow/react';
import { KeyRound, Link2 } from 'lucide-react';
import { handleId, type GroupNode, type TableNode } from './layout';

export const TableNodeView = memo(function TableNodeView({ data, selected }: NodeProps<TableNode>) {
  const { table, color, columns, hiddenCount, foreignKeyColumns, referencedColumns, dimmed, matched } =
    data;
  const isView = !table.kind.includes('table') || table.kind.includes('foreign');
  const classes = [
    'table-node',
    selected ? 'is-selected' : '',
    dimmed ? 'is-dimmed' : '',
    matched ? 'is-matched' : '',
  ].join(' ');

  return (
    <article className={classes} style={{ '--schema': color } as React.CSSProperties}>
      <Handle id={handleId('in')} type="target" position={Position.Left} className="table-handle" />
      <Handle id={handleId('out')} type="source" position={Position.Right} className="table-handle" />
      <header className="table-node__header">
        <div className="table-node__title">
          <span className="table-node__schema">{table.schema}</span>
          <strong title={`${table.schema}.${table.name}`}>{table.name}</strong>
        </div>
        <div className="table-node__badges">
          {isView && <span className="badge badge--kind">{table.kind}</span>}
          {table.kind.includes('table') && table.estimated_rows > 0 && (
            <span className="badge" title="Estimated rows">
              {compactNumber(table.estimated_rows)}
            </span>
          )}
        </div>
      </header>

      {columns.length > 0 && (
        <div className="table-node__columns">
          {columns.map((column) => {
            const isForeign = foreignKeyColumns.includes(column.name);
            const isReferenced = referencedColumns.includes(column.name);
            return (
              <div className="column-row" key={column.name}>
                {isForeign && (
                  <Handle
                    id={handleId('in', column.name)}
                    type="target"
                    position={Position.Left}
                    className="column-handle"
                  />
                )}
                <span className="column-row__icon" aria-hidden="true">
                  {column.primary_key ? (
                    <KeyRound size={12} className="icon-pk" />
                  ) : isForeign ? (
                    <Link2 size={12} className="icon-fk" />
                  ) : null}
                </span>
                <span className={`column-row__name ${column.primary_key ? 'is-pk' : ''}`}>
                  {column.name}
                </span>
                {column.unique && !column.primary_key && <span className="flag">UQ</span>}
                <span className="column-row__type" title={column.data_type}>
                  {shortType(column.data_type)}
                  {column.nullable ? '?' : ''}
                </span>
                {isReferenced && (
                  <Handle
                    id={handleId('out', column.name)}
                    type="source"
                    position={Position.Right}
                    className="column-handle"
                  />
                )}
              </div>
            );
          })}
        </div>
      )}
      {hiddenCount > 0 && (
        <footer className="table-node__more">
          {columns.length > 0 ? `+${hiddenCount} more columns` : `${hiddenCount} columns`}
        </footer>
      )}
    </article>
  );
});

export const GroupNodeView = memo(function GroupNodeView({ data }: NodeProps<GroupNode>) {
  return (
    <section className="schema-group" style={{ '--schema': data.color } as React.CSSProperties}>
      <header>
        <span className="schema-group__dot" />
        <strong>{data.schema}</strong>
        <span>{data.tables} tables</span>
      </header>
    </section>
  );
});

const TYPE_ALIASES: Record<string, string> = {
  'timestamp with time zone': 'timestamptz',
  'timestamp without time zone': 'timestamp',
  'time with time zone': 'timetz',
  'time without time zone': 'time',
  'character varying': 'varchar',
  'double precision': 'float8',
  boolean: 'bool',
  integer: 'int4',
  bigint: 'int8',
  smallint: 'int2',
};

export function shortType(type: string) {
  const base = type.replace(/\(.*\)/, '').trim();
  const alias = TYPE_ALIASES[base];
  return alias ? type.replace(base, alias) : type;
}

export function compactNumber(value: number) {
  return new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 }).format(
    value,
  );
}
