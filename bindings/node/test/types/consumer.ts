import {
  ClickError, CommandBuilder, GroupBuilder, Outcome, PathFlavor, Snapshot, type CallbackContext,
} from '../..';

const callback = (context: CallbackContext): string => {
  context.stdout('hello');
  return 'done';
};
const leaf = new CommandBuilder('leaf').configure({ help: null, addHelpOption: true })
  .boolOption('--flag').stringArgument('name').callback(callback).finish();
const root = new GroupBuilder('root').configure({ chain: false, subcommandMetavar: 'ACTION' })
  .command(leaf, { name: 'run', aliases: ['r'] }).finish();
const result = root.invoke({ argv: ['leaf', 'Ada'], env: {}, cwd: '/', pathFlavor: PathFlavor.Posix });
const outcome: 1 | 2 | 3 | 4 | 5 = result.outcome;
if (outcome === Outcome.Completed) result.value().read();
new Snapshot(new ArrayBuffer(2)).bytes();
new ClickError('expected', 2);
// @ts-expect-error path flavor is a frozen wire enum
root.invoke({ pathFlavor: 3 });
// @ts-expect-error configuration rejects unknown keys
new CommandBuilder('bad').configure({ unknown: true });
// @ts-expect-error aliases are strings
new GroupBuilder('bad').command(leaf, { aliases: [1] });
