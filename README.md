# Ada

A calm mail client for people who work for themselves, on Mac and Windows. This is an early alpha for one Gmail account.

**Works now:** sign in with Google, your inbox with older mail as you scroll, search in the whole mailbox, files and pictures that come with a mail, archive, stars, labels, putting mail off until later, undo, sorting new mail into what needs you and what does not, dark and light, and updates that arrive by themselves. Saved mail opens without a network.

**Not yet:** writing and sending, and everything else the assistant will do. An AI only reads your mail if you switch sorting on.

## Connect Gmail

Each person uses their own Google key, in Google's [Personal mode](https://support.google.com/cloud/answer/15544987#personal-mode-onboarding). It works only for the account that made it, needs no review by Google, and its sign-in is not cut off after seven days.

1. Open [Personal mode](https://console.cloud.google.com/auth/overview/personal), pick **Desktop app**, press **Continue**, then **Download JSON**. Google shows the key only once, so keep the file.
2. Turn on [Gmail and Google Drive](https://console.cloud.google.com/flows/enableapi?apiid=gmail.googleapis.com,drive.googleapis.com) for the same project. Drive is only for a hidden file that keeps your computers alike.
3. Start Ada, choose the file, and sign in with the same Google account.

The same file works on your other computer.

If you connected before version 0.4.0, turn on the [Google Drive API](https://console.cloud.google.com/apis/library/drive.googleapis.com) for your project, then press **Sign in again** in Settings on each computer. Without it everything works, but Later and the settings stay on the one computer.

## Sorting

Switch on **Sort new mail** in Settings and choose what does it:

- **Claude**, with a [Claude key](https://platform.claude.com/settings/keys). It is billed by Anthropic, apart from any subscription.
- **Ollama**, on your own computer. Install [Ollama](https://ollama.com/download), fetch a model and pick it in Settings. A good first one is `ollama pull gemma4:e4b`, or `gemma4:12b` for a graphics card with 16 GB. On an RTX 5080 they sorted 61 and 60 of 64 invented mails in English and Danish right, in less than half a second each. `gemma4:e4b` put one mail that needed an answer among those that need nothing, and `gemma4:12b` none. Your own mail will differ, so look through the groups before you archive them. Ada leaves out models that run on Ollama's servers.

Your computers share this choice, but each has its own key or model. One that has neither leaves the sorting to the others. Ada puts what needs you in Today, with one line about each mail, and the rest in groups you can archive at once. If a mail is sorted wrongly, search for **Move to Needs you** or **Move out of Needs you** with Ctrl K.

## Shortcuts

| Key | Does |
| --- | --- |
| J, K | Next, previous |
| Enter | Open |
| E | Archive |
| H | Later: put off until a day you pick or type |
| S | Star, or remove the star |
| L | Label |
| Z | Undo the last archive or Later |
| Ctrl K or ⌘K, / | Search mail or find an action |
| T | Today, while sorting is on |
| I | Inbox |
| Esc | Back |

## Your mail and your privacy

- Ada talks to Gmail straight from your computer. There is no server and no tracking.
- When it starts and every six hours, Ada asks GitHub whether there is a newer version. Nothing about you or your mail goes along.
- Mail is saved in `mail.db` in the app's own folder. The file is not encrypted by Ada, so turn on FileVault or BitLocker.
- The Google sign-in and the key's secret are kept in Keychain or Windows Credential Manager.
- A search goes to Gmail and to the mail saved on your computer, nowhere else.
- While sorting with Ollama is on, new mail is read by the model on your computer and goes nowhere else. Ada never turns to Claude instead.
- While sorting with Claude is on, each new mail in your inbox from the last seven days goes to Anthropic: who it is from and to, the subject, the names of attached files, whether you wrote in the conversation before, and the first 6,000 characters of the newest message. Never the files themselves. With Opus 5.6, Anthropic [keeps it for 30 days](https://platform.claude.com/docs/en/build-with-claude/data-retention). Your Claude key stays in this computer's password store.
- Later dates, how mail was sorted (with its one line) and the sorting settings are kept in a hidden file in your Google Drive, which only Ada can see. To delete it, open Drive's settings, then **Manage apps**. Ada cannot see your other files.
- Files stay in Gmail until you open or save one. Then it is put in Downloads, where it stays after you sign out. Ada opens documents, pictures, sound and film. Everything else, such as programs and web pages, it only saves.
- Images from the web stay off until you ask for them. Pictures sent inside the mail show at once.
- Ada asks Google for permission to read and change mail, the narrowest one that allows archiving. The same permission covers sending, which Ada does not do yet. Today it archives, stars, labels, puts mail off, and marks it as read. It never deletes.
- Signing out removes the mail, the sign-in and the key from the computer.

## Development

Needs [Node](https://nodejs.org) 22 and what [Tauri](https://v2.tauri.app/start/prerequisites/) asks for.

```sh
npm install
npm run app       # the app
npm run dev       # only the screens, with sample mail, in a browser
npm test
cargo test --manifest-path src-tauri/Cargo.toml
```

To run the app without a Google account, start `node scripts/fake-google.mjs` and set `ADA_FAKE_GOOGLE=http://127.0.0.1:8787`. This works in development builds only.

The **Installers** workflow under Actions builds the Mac and Windows installers when you start it, and puts them under Releases. They are not signed by Apple or Microsoft yet, so both systems warn before opening them the first time.

### Updates

An installed Ada fetches a new version in the background and offers **Restart to update**. It never restarts by itself. To release one:

1. Raise `version` in `package.json` and merge that to `main`.
2. Start the **Installers** workflow. It publishes the installers and `latest.json`, the file Ada reads. A version can only be released once.

Every update is signed, and Ada refuses one that does not match `pubkey` in `tauri.conf.json`. The private half is the repository secret `TAURI_SIGNING_PRIVATE_KEY`, made with `npx tauri signer generate`. Keep a copy somewhere safe: without it, installed copies cannot be updated and have to be installed again by hand.

After an update, a Mac may ask for your password before Ada can read its sign-in from Keychain. That stops once Ada is signed with an Apple developer certificate.

Development builds never look for updates, unless `ADA_UPDATES` holds the address of a `latest.json` and `ADA_UPDATES_KEY` the public key to check it with.

### How mail gets here

- Google allows 6,000 units a minute. A line in the list costs 20, a search result 40 and a whole conversation 120. So lines come first, and texts follow in the background, newest first.
- Ada counts what it uses and stops just short of the limit, because calls that Google refuses count too. Background work pauses at 4,000, lists and searches at 5,300, and an opened mail may use the rest. The window says so when something has to wait.
- The stand-in for Google keeps the same limit, so slowness shows up there too.
- `inbox-from` in the database marks how far down the inbox is complete. A search can save something older, and it stays out of the list until the list gets there.

### Later and your other computers

- Mail that is put off leaves the inbox and gets the Gmail label **Ada/Later**, so it is easy to find without Ada. When its time comes, an Ada that is running puts it back at the top. A new reply brings it back early.
- The dates cannot live in Gmail, so they are in `ada.json` in the app's hidden Drive folder. Each entry has a time, and the newest wins. Entries are dropped after 90 days, unless the mail is still put off.
- The stand-in for Google also stands in for Drive and for sorting. Any key works there except `wrong`. It plays Ollama too, or a computer where Ollama does not answer with `NO_OLLAMA=1`.

## Licence

Apache-2.0. See [NOTICE](NOTICE).
