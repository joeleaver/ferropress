# Forms

A form collects what visitors send you: a contact form, a sign-up, an RSVP. You write it in the
admin like a page, show it in any post or page, and read what comes in from the Submissions inbox.
Everything here can also be done by an agent over MCP ([docs/mcp.md](mcp.md#forms)).

The design, with every rule and the reasons for it, is
[docs/design/forms.md](design/forms.md). This page is the guide for whoever runs the site.

Status: the admin's Forms screen, the inbox and the MCP tools are in place. Taking submissions on
the public site, the actions that send them on (a webhook, a plugin), and the sweep that deletes
them when their time is up are later units of the same design, and this page grows with them.

## Who can do what

Editors and Administrators manage forms and read submissions (`ManageForms`). Any author may show
a form in their posts and pages, but not change it or read what it collects.

## Make a form

**Forms › New form** opens the form editor, which looks like the post editor because it works the
same way. A new form starts with an email field, a message field and a **Send** button.

- Write any text you like around the fields: an introduction, headings, a note under a question.
- Add a field from the **+** beside a line: Text, Email, Message, Number, Link, Phone, Date,
  Checkbox, Choice or Hidden. **Submit button** adds the button (a form has exactly one).
- Click a field's **Field settings** to change it: its label, the name its answers are stored
  under, its help text, whether it is required, and what its kind allows (a placeholder, the
  longest answer, the rows of a message box, the lowest and highest number or date, a choice's
  options and whether it shows as a list, buttons or boxes). A hidden field holds a value you set,
  which every submission carries (a campaign name, say).
- The settings panel (**Settings**, at the top) says whether the form is open or closed, what a
  visitor sees after a good submission (a message, or one of your pages), the message shown while
  it is closed, how long submissions are kept, and the least time a person takes to fill it in
  (anything sent faster is marked suspect: people take a moment, scripts don't).

**Save** puts the form live as it is, wherever it shows. Forms have no drafts.

### Names, and changing a form that has answers

Each field's answers are stored under its **name** (`email`, `your_topic`). While a field is new,
its name follows its label; once the form is saved, the name stays put whatever the label becomes,
so its answers stay in one column of the inbox and the export.

Changing what a form asks is safe. Answers already stored keep the labels they were sent with, and
a field you remove or rename still shows in the inbox, as an earlier field. When a save would
remove a field or change its kind and the form already has submissions, the editor says which
fields and asks before saving.

If someone else saved the form since you opened it, your save is refused rather than writing over
theirs. Copy what you changed, open the form again, and redo it.

## Show a form

In a post or page, the **+** beside a line lists your forms under **Form**. The form shows as a card
in the editor with its title and state. **Edit form** opens it in the form editor (after asking
about any unsaved changes to the post), **Change** swaps it for another form, and **Remove** takes it
out of the post.

A closed form shows its closed message, its fields disabled. A form in the trash shows nothing at
all, and the card in the editor says so.

## The Forms list

**Forms** lists every form with its status, how many submissions it has (and how many are new),
where it shows, and when it last changed. From a row you can open it, **Copy** it (a new form with
the same fields and settings, and no submissions), or move it to the **Trash**. A form in the trash
keeps its submissions and can be restored. **Delete for good** (from the trash) deletes it with all
its submissions, and is refused while a post, page or widget still shows it.

## The Submissions inbox

**Forms › Submissions** shows what visitors sent through every form, newest first, or through one
form (choose it, or click a form's count in the Forms list).

- **Inbox, Suspect, Spam.** The checks a submission passes decide its tab. Suspect means a weak
  signal (sent too fast, say), and spam a failed check. Its actions are held back until you mark it.
- **Filters.** By form, unread only, the days it was sent, and **Find**: a value someone typed,
  such as an email address, across every field.
- **Tick rows** to mark them read, unread, spam or not spam, or to delete them. **Delete all that
  match** deletes every submission the filters match, the ones not loaded yet included.
- **Open a submission** to read it: each answer under the label the visitor saw, what the checks
  noticed, and where its actions delivered it. Opening it marks it read.
- **Export.** JSON for any view, CSV once you choose a form (one column per field: the current
  ones, then earlier ones). The export follows the filters you have set.

Values are shown as plain text, exactly as typed: nothing a visitor writes is ever run or rendered
as markup in the admin.

### Personal data

Submissions hold what people told you about themselves, so treat them with care. When someone asks
what the site holds about them, **Find** their email address with no form chosen: that shows every
submission it appears in. Export them to send to the person, or tick them (or **Delete all that
match**) to erase them. Deleting a submission can't be undone: personal data has no trash.
