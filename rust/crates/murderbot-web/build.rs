fn main() {
	#[cfg(target_os = "windows")]
	{
		let mut res = winres::WindowsResource::new();
		res.set_icon("../../../../arista-bot.ico");
		res.set("CompanyName", "Arista Bot");
		res.set("FileDescription", "Arista Bot Automation Console");
		res.set("ProductName", "Arista Bot");
		let _ = res.compile();
	}
}